//! リクエスト DTO のバリデーション (Jakarta Bean Validation + Hibernate Validator 相当)。
//!
//! DTO は [`Validate`] を実装し、`validate` の中で制約を DTO の項目順に、
//! 1 項目の中では `NotNull/NotBlank → Size → Email/Pattern → Min/Max` の順に呼ぶ。
//! Java では 1 項目に複数の違反があるとき、どれが返るかは不定だったため、Rust 版ではこの順に固定する。

pub mod email;
pub mod rules;

use crate::util::jackson::FromJson;
use crate::util::locale::Locale;

/// 制約の種類。既定メッセージの差し込みに使う値を持つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Constraint {
    NotBlank,
    NotNull,
    Size { min: i32, max: i32 },
    Email,
    Pattern { regexp: &'static str },
    Min(i64),
    Max(i64),
}

impl Constraint {
    /// Hibernate Validator 9.0.1 の既定メッセージ (ValidationMessages / ValidationMessages_ja)。
    pub fn default_message(&self, locale: Locale) -> String {
        match (self, locale) {
            (Self::NotBlank, Locale::Ja) => "空白は許可されていません".to_owned(),
            (Self::NotBlank, Locale::En) => "must not be blank".to_owned(),
            (Self::NotNull, Locale::Ja) => "null は許可されていません".to_owned(),
            (Self::NotNull, Locale::En) => "must not be null".to_owned(),
            (Self::Size { min, max }, Locale::Ja) => format!("{min} から {max} の間のサイズにしてください"),
            (Self::Size { min, max }, Locale::En) => format!("size must be between {min} and {max}"),
            (Self::Email, Locale::Ja) => "電子メールアドレスとして正しい形式にしてください".to_owned(),
            (Self::Email, Locale::En) => "must be a well-formed email address".to_owned(),
            (Self::Pattern { regexp }, Locale::Ja) => format!("正規表現 \"{regexp}\" にマッチさせてください"),
            (Self::Pattern { regexp }, Locale::En) => format!("must match \"{regexp}\""),
            (Self::Min(value), Locale::Ja) => format!("{value} 以上の値にしてください"),
            (Self::Min(value), Locale::En) => format!("must be greater than or equal to {value}"),
            (Self::Max(value), Locale::Ja) => format!("{value} 以下の値にしてください"),
            (Self::Max(value), Locale::En) => format!("must be less than or equal to {value}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Violation {
    field: &'static str,
    constraint: Constraint,
    /// アノテーションの `message` 属性。指定があれば言語に関係なくこの文言を使う
    message: Option<&'static str>,
}

/// 制約違反の集まり。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Violations(Vec<Violation>);

impl Violations {
    fn push(&mut self, field: &'static str, constraint: Constraint, message: Option<&'static str>) {
        self.0.push(Violation {
            field,
            constraint,
            message,
        });
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `@NotBlank` (null も違反)
    pub fn not_blank(&mut self, field: &'static str, value: Option<&str>, message: Option<&'static str>) {
        if value.is_none_or(rules::is_java_blank) {
            self.push(field, Constraint::NotBlank, message);
        }
    }

    /// `@NotNull`
    pub fn not_null<T>(&mut self, field: &'static str, value: Option<&T>, message: Option<&'static str>) {
        if value.is_none() {
            self.push(field, Constraint::NotNull, message);
        }
    }

    /// `@Size` (文字列。長さは UTF-16 のコード単位数。null は有効)
    pub fn size(
        &mut self,
        field: &'static str,
        value: Option<&str>,
        min: i32,
        max: i32,
        message: Option<&'static str>,
    ) {
        if let Some(value) = value {
            let len = rules::utf16_len(value);
            let too_short = usize::try_from(min).is_ok_and(|min| len < min);
            let too_long = usize::try_from(max).is_ok_and(|max| len > max);
            if too_short || too_long {
                self.push(field, Constraint::Size { min, max }, message);
            }
        }
    }

    /// `@Email` (null と空文字は有効)
    pub fn email(&mut self, field: &'static str, value: Option<&str>, message: Option<&'static str>) {
        if value.is_some_and(|v| !email::is_valid_email(v)) {
            self.push(field, Constraint::Email, message);
        }
    }

    /// `@Pattern` (null は有効)。Rust の regex で表せない正規表現もあるため、判定は関数で渡す。
    pub fn pattern(
        &mut self,
        field: &'static str,
        value: Option<&str>,
        matches: fn(&str) -> bool,
        regexp: &'static str,
        message: Option<&'static str>,
    ) {
        if value.is_some_and(|v| !matches(v)) {
            self.push(field, Constraint::Pattern { regexp }, message);
        }
    }

    /// `@Min` (null は有効)
    pub fn min(&mut self, field: &'static str, value: Option<i64>, min: i64, message: Option<&'static str>) {
        if value.is_some_and(|v| v < min) {
            self.push(field, Constraint::Min(min), message);
        }
    }

    /// `@Max` (null は有効)
    pub fn max(&mut self, field: &'static str, value: Option<i64>, max: i64, message: Option<&'static str>) {
        if value.is_some_and(|v| v > max) {
            self.push(field, Constraint::Max(max), message);
        }
    }

    /// エラーレスポンスの `details` にする内容。Java 版 `GlobalExceptionHandler` と同様に、
    /// 項目ごとに最初の 1 件だけを出す (項目の順序は最初に違反が見つかった順)。
    pub fn into_details(self, locale: Locale) -> Vec<FieldError> {
        let mut details: Vec<FieldError> = Vec::new();
        for violation in self.0 {
            if details.iter().any(|d| d.field == violation.field) {
                continue;
            }
            let message = violation
                .message
                .map_or_else(|| violation.constraint.default_message(locale), str::to_owned);
            details.push(FieldError {
                field: violation.field.to_owned(),
                message,
            });
        }
        details
    }
}

/// 項目ごとのエラー (エラーレスポンスの details の 1 件)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub field: String,
    pub message: String,
}

/// リクエスト DTO のバリデーション。
pub trait Validate {
    fn validate(&self, violations: &mut Violations);
}

/// バリデーションを通ったリクエスト本文。`Raw` (全項目が Option の DTO) を検証してから変換する
/// (Spring MVC の `@Valid @RequestBody`)。
pub trait ValidatedBody: Sized {
    type Raw: FromJson + Validate;

    /// 検証済みの値から作る。必須項目は検証で null でないことが保証されている。
    fn from_valid(raw: Self::Raw) -> Self;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn details(violations: Violations, locale: Locale) -> Vec<(String, String)> {
        violations
            .into_details(locale)
            .into_iter()
            .map(|d| (d.field, d.message))
            .collect()
    }

    #[test]
    fn default_messages_match_hibernate_bundles() {
        let cases = [
            (Constraint::NotBlank, "空白は許可されていません", "must not be blank"),
            (Constraint::NotNull, "null は許可されていません", "must not be null"),
            (
                Constraint::Size { min: 3, max: 50 },
                "3 から 50 の間のサイズにしてください",
                "size must be between 3 and 50",
            ),
            (
                Constraint::Email,
                "電子メールアドレスとして正しい形式にしてください",
                "must be a well-formed email address",
            ),
            (
                Constraint::Pattern { regexp: "^a$" },
                "正規表現 \"^a$\" にマッチさせてください",
                "must match \"^a$\"",
            ),
            (
                Constraint::Min(1),
                "1 以上の値にしてください",
                "must be greater than or equal to 1",
            ),
            (
                Constraint::Max(50),
                "50 以下の値にしてください",
                "must be less than or equal to 50",
            ),
        ];
        for (constraint, ja, en) in cases {
            assert_eq!(constraint.default_message(Locale::Ja), ja);
            assert_eq!(constraint.default_message(Locale::En), en);
        }
    }

    #[test]
    fn not_blank_rejects_null_and_java_blank() {
        let mut v = Violations::default();
        v.not_blank("a", None, None);
        v.not_blank("b", Some(""), None);
        v.not_blank("c", Some("\u{3000}"), Some("必須です"));
        v.not_blank("d", Some("x"), None);
        v.not_blank("e", Some("\u{00A0}"), None);
        assert_eq!(
            details(v, Locale::Ja),
            vec![
                ("a".into(), "空白は許可されていません".into()),
                ("b".into(), "空白は許可されていません".into()),
                ("c".into(), "必須です".into()),
            ]
        );
    }

    #[test]
    fn not_null() {
        let mut v = Violations::default();
        v.not_null::<i32>("a", None, None);
        v.not_null("b", Some(&1), None);
        assert_eq!(details(v, Locale::En), vec![("a".into(), "must not be null".into())]);
    }

    #[test]
    fn size_uses_utf16_length_and_ignores_null() {
        let mut v = Violations::default();
        v.size("null", None, 3, 50, None);
        v.size("short", Some("ab"), 3, 50, None);
        v.size("ok_min", Some("abc"), 3, 50, None);
        v.size("ok_max", Some(&"a".repeat(50)), 3, 50, None);
        v.size("long", Some(&"a".repeat(51)), 3, 50, None);
        // 絵文字 2 文字は UTF-16 で 4 単位
        v.size("emoji", Some("😀😀"), 0, 3, Some("3文字以内"));
        v.size("zero_min", Some(""), 0, 255, None);
        assert_eq!(
            details(v, Locale::Ja),
            vec![
                ("short".into(), "3 から 50 の間のサイズにしてください".into()),
                ("long".into(), "3 から 50 の間のサイズにしてください".into()),
                ("emoji".into(), "3文字以内".into()),
            ]
        );
    }

    #[test]
    fn email_ignores_null_and_empty() {
        let mut v = Violations::default();
        v.email("null", None, None);
        v.email("empty", Some(""), None);
        v.email("ok", Some("a@example.com"), None);
        v.email("ng", Some("invalid"), None);
        assert_eq!(
            details(v, Locale::En),
            vec![("ng".into(), "must be a well-formed email address".into())]
        );
    }

    #[test]
    fn pattern_uses_given_matcher() {
        let mut v = Violations::default();
        v.pattern(
            "null",
            None,
            rules::matches_password_complexity,
            rules::PASSWORD_COMPLEXITY_REGEXP,
            None,
        );
        v.pattern(
            "ok",
            Some("Password1!"),
            rules::matches_password_complexity,
            rules::PASSWORD_COMPLEXITY_REGEXP,
            None,
        );
        v.pattern("ng", Some("password"), rules::matches_password_complexity, "^x$", None);
        assert_eq!(
            details(v, Locale::Ja),
            vec![("ng".into(), "正規表現 \"^x$\" にマッチさせてください".into())]
        );
    }

    #[test]
    fn min_and_max_ignore_null() {
        let mut v = Violations::default();
        v.min("a", None, 1, None);
        v.min("b", Some(0), 1, None);
        v.min("c", Some(1), 1, None);
        v.max("d", None, 50, None);
        v.max("e", Some(51), 50, None);
        v.max("f", Some(50), 50, None);
        assert_eq!(
            details(v, Locale::Ja),
            vec![
                ("b".into(), "1 以上の値にしてください".into()),
                ("e".into(), "50 以下の値にしてください".into()),
            ]
        );
    }

    #[test]
    fn only_first_violation_per_field_is_reported() {
        let mut v = Violations::default();
        assert!(v.is_empty());
        v.not_blank("username", Some(" "), None);
        v.size("username", Some(" "), 3, 50, None);
        v.not_null::<i32>("totalItems", None, Some("処理件数は必須です"));
        assert!(!v.is_empty());
        assert_eq!(
            details(v, Locale::Ja),
            vec![
                ("username".into(), "空白は許可されていません".into()),
                ("totalItems".into(), "処理件数は必須です".into()),
            ]
        );
    }
}
