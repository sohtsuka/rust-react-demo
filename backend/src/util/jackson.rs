//! Jackson (Spring Boot 4 の既定設定) と同じ規則で JSON のリクエスト本文を読む。
//!
//! Jackson は型変換が寛容で (数値→文字列、小数→整数の切り捨て、序数→enum など)、serde の derive では
//! 再現できない。そこで本文を「キー → 生の JSON 値」に読み込み (重複キーは後勝ち、未知のキーは無視)、
//! 項目ごとに変換する。規則は Java 版の実機で確認したもの (MIGRATION_PLAN.md §6.4.3)。

use std::collections::HashMap;

use serde_json::value::RawValue;

/// 本文を読めなかった (`HttpMessageNotReadableException` 相当)。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("JSON の形式または型が正しくありません: {0}")]
pub struct NotReadable(pub String);

/// JSON オブジェクト。
#[derive(Debug)]
pub struct JsonObject {
    fields: HashMap<String, Box<RawValue>>,
}

/// JSON 本文から作れる型 (Jackson でデシリアライズされるリクエスト DTO)。
pub trait FromJson: Sized {
    fn from_json(object: &JsonObject) -> Result<Self, NotReadable>;
}

/// 名前と序数で Jackson の enum 変換を行える列挙型。
pub trait JacksonEnum: Sized + Copy + 'static {
    /// 宣言順 (序数の順) の全要素
    const VARIANTS: &'static [Self];
    fn name(self) -> &'static str;
}

/// JSON の値の種類。
enum Value<'a> {
    Null,
    Bool(bool),
    /// 数値 (元の表記のまま)
    Number(&'a str),
    String(String),
    /// 配列・オブジェクト
    Structure,
}

fn classify(raw: &RawValue) -> Value<'_> {
    let text = raw.get();
    match text.as_bytes().first() {
        Some(b'n') => Value::Null,
        Some(b't') => Value::Bool(true),
        Some(b'f') => Value::Bool(false),
        // RawValue は妥当な JSON しか保持しないため、文字列の解釈は失敗しない
        Some(b'"') => Value::String(serde_json::from_str(text).unwrap_or_default()),
        Some(b'[' | b'{') => Value::Structure,
        _ => Value::Number(text),
    }
}

impl JsonObject {
    /// 本文を読む。トップレベルがオブジェクトでない、末尾に余分な文字がある等は読めない。
    pub fn parse(body: &[u8]) -> Result<Self, NotReadable> {
        let fields = serde_json::from_slice(body).map_err(|e| NotReadable(e.to_string()))?;
        Ok(Self { fields })
    }

    fn value(&self, name: &str) -> Value<'_> {
        self.fields.get(name).map_or(Value::Null, |raw| classify(raw))
    }

    /// `Integer` 項目。
    pub fn integer(&self, name: &str) -> Result<Option<i32>, NotReadable> {
        let invalid = |detail: &str| NotReadable(format!("{name}: {detail}"));
        match self.value(name) {
            Value::Null => Ok(None),
            Value::Number(text) => number_to_int(text).map(Some).ok_or_else(|| invalid(text)),
            Value::String(text) => {
                let trimmed = java_trim(&text);
                if trimmed.is_empty() {
                    return Ok(None);
                }
                java_parse_int(trimmed).map(Some).ok_or_else(|| invalid(&text))
            }
            Value::Bool(_) | Value::Structure => Err(invalid("not an integer")),
        }
    }

    /// `String` 項目。数値は元の表記のまま、真偽値は "true" / "false" になる。
    pub fn string(&self, name: &str) -> Result<Option<String>, NotReadable> {
        match self.value(name) {
            Value::Null => Ok(None),
            Value::String(text) => Ok(Some(text)),
            Value::Number(text) => Ok(Some(text.to_owned())),
            Value::Bool(value) => Ok(Some(value.to_string())),
            Value::Structure => Err(NotReadable(format!("{name}: not a string"))),
        }
    }

    /// `Boolean` 項目。
    pub fn boolean(&self, name: &str) -> Result<Option<bool>, NotReadable> {
        let invalid = || NotReadable(format!("{name}: not a boolean"));
        match self.value(name) {
            Value::Null => Ok(None),
            Value::Bool(value) => Ok(Some(value)),
            // 整数は 0 なら false、それ以外は true。小数は不可
            Value::Number(text) if is_integer_literal(text) => {
                Ok(Some(text.trim_start_matches('-').bytes().any(|b| b != b'0')))
            }
            Value::String(text) if text.is_empty() => Ok(None),
            Value::String(text) => match java_trim(&text) {
                // 空白だけの文字列は (null ではなく) false になる
                "" | "false" | "False" | "FALSE" => Ok(Some(false)),
                "true" | "True" | "TRUE" => Ok(Some(true)),
                _ => Err(invalid()),
            },
            Value::Number(_) | Value::Structure => Err(invalid()),
        }
    }

    /// enum 項目。名前 (前後の空白は無視) のほか、整数・数字の文字列を序数として受け付ける。
    pub fn enumeration<E: JacksonEnum>(&self, name: &str) -> Result<Option<E>, NotReadable> {
        let invalid = || NotReadable(format!("{name}: not one of the enum values"));
        let by_ordinal = |text: &str| text.parse::<usize>().ok().and_then(|i| E::VARIANTS.get(i).copied());
        match self.value(name) {
            Value::Null => Ok(None),
            Value::Number(text) if is_integer_literal(text) => by_ordinal(text).map(Some).ok_or_else(invalid),
            Value::String(text) => {
                let trimmed = java_trim(&text);
                let by_name = E::VARIANTS.iter().copied().find(|v| v.name() == trimmed);
                let ordinal = || {
                    trimmed
                        .bytes()
                        .all(|b| b.is_ascii_digit())
                        .then(|| by_ordinal(trimmed))
                        .flatten()
                };
                by_name.or_else(ordinal).map(Some).ok_or_else(invalid)
            }
            Value::Number(_) | Value::Bool(_) | Value::Structure => Err(invalid()),
        }
    }
}

fn is_integer_literal(text: &str) -> bool {
    !text.contains(['.', 'e', 'E'])
}

/// JSON の数値を int にする。整数はそのまま (範囲外は不可)、小数は int の範囲内なら 0 方向に切り捨てる。
fn number_to_int(text: &str) -> Option<i32> {
    if is_integer_literal(text) {
        return text.parse().ok();
    }
    // JSON として妥当な数値は必ず f64 として解析できる (桁あふれは無限大 → 範囲外)
    let value: f64 = text.parse().unwrap_or(f64::NAN);
    let in_range = (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value);
    // 範囲内を確認済みなので切り捨て変換は失われない
    #[allow(clippy::cast_possible_truncation)]
    in_range.then(|| value.trunc() as i32)
}

/// Java の `String.trim()` (U+0020 以下の文字を前後から取り除く)。
pub fn java_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c <= '\u{20}')
}

/// Unicode の 10 進数字の各ブロックの「0」 (JDK 25 の `Character.digit(char, 10)` のうち BMP 内のもの)。
/// `Integer.parseInt` は UTF-16 の 1 文字ずつ判定するため、BMP 外の数字は受け付けない。
const DIGIT_ZEROS: [u32; 37] = [
    0x0030, 0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0DE6,
    0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40,
    0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10,
];

fn java_digit(c: char) -> Option<i64> {
    let cp = u32::from(c);
    DIGIT_ZEROS
        .iter()
        .find(|&&zero| (zero..zero + 10).contains(&cp))
        .map(|&zero| i64::from(cp - zero))
}

/// Java の `Integer.parseInt(text)` (符号 `+` / `-` の後に 1 文字以上の数字。Unicode の数字も可)。
fn java_parse_int(text: &str) -> Option<i32> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    if digits.is_empty() {
        return None;
    }
    let mut value: i64 = 0;
    for c in digits.chars() {
        value = value * 10 + java_digit(c)?;
        if value > 1 << 31 {
            return None;
        }
    }
    i32::try_from(if negative { -value } else { value }).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::enums::UserRole;

    fn object(json: &str) -> JsonObject {
        JsonObject::parse(json.as_bytes()).unwrap()
    }

    fn int(json_value: &str) -> Result<Option<i32>, NotReadable> {
        object(&format!(r#"{{"v":{json_value}}}"#)).integer("v")
    }

    fn string(json_value: &str) -> Result<Option<String>, NotReadable> {
        object(&format!(r#"{{"v":{json_value}}}"#)).string("v")
    }

    fn boolean(json_value: &str) -> Result<Option<bool>, NotReadable> {
        object(&format!(r#"{{"v":{json_value}}}"#)).boolean("v")
    }

    fn role(json_value: &str) -> Result<Option<UserRole>, NotReadable> {
        object(&format!(r#"{{"v":{json_value}}}"#)).enumeration("v")
    }

    #[test]
    fn parse_requires_single_object() {
        for body in ["", "[1]", "\"str\"", "null", "{", r#"{"a":1} trailing"#, r#"{"a":01}"#] {
            assert!(JsonObject::parse(body.as_bytes()).is_err(), "{body}");
        }
        // 重複キーは後勝ち、未知のキーは無視
        let o = object(r#"{"jobName":"x","jobName":"dup","foo":[1]}"#);
        assert_eq!(o.string("jobName").unwrap().as_deref(), Some("dup"));
        assert_eq!(o.string("missing").unwrap(), None);
    }

    #[test]
    fn integer_follows_jackson() {
        // 実機で確認した規則 (§6.4.3)
        let ok = [
            ("2", Some(2)),
            ("-2147483648", Some(i32::MIN)),
            ("2.5", Some(2)),
            ("-2.9", Some(-2)),
            ("2e0", Some(2)),
            ("1.0e0", Some(1)),
            (r#""2""#, Some(2)),
            (r#"" 2""#, Some(2)),
            (r#""+3""#, Some(3)),
            (r#""٣""#, Some(3)),
            (r#""-12""#, Some(-12)),
            (r#""-2147483648""#, Some(i32::MIN)),
            (r#""""#, None),
            (r#""   ""#, None),
            ("null", None),
        ];
        for (value, expected) in ok {
            assert_eq!(int(value), Ok(expected), "{value}");
        }
        for value in [
            "2147483648",
            "1e10",
            "2147483647.9",
            "-2147483648.5",
            r#""2.5""#,
            r#""3.0""#,
            r#""0x10""#,
            r#""abc""#,
            r#""2147483648""#,
            r#""99999999999""#,
            r#""+""#,
            r#""-""#,
            r#""😀""#,
            "true",
            "[2]",
            "{}",
        ] {
            assert!(int(value).is_err(), "{value}");
        }
    }

    #[test]
    fn string_follows_jackson() {
        let cases = [
            (r#""x""#, Some("x")),
            ("1e2", Some("1e2")),
            ("1.50", Some("1.50")),
            ("-0", Some("-0")),
            ("12345678901234567890", Some("12345678901234567890")),
            ("true", Some("true")),
            ("false", Some("false")),
            ("null", None),
        ];
        for (value, expected) in cases {
            assert_eq!(string(value), Ok(expected.map(str::to_owned)), "{value}");
        }
        assert!(string("[\"a\"]").is_err());
        assert!(string("{}").is_err());
    }

    #[test]
    fn boolean_follows_jackson() {
        let cases = [
            ("true", Some(true)),
            ("false", Some(false)),
            ("0", Some(false)),
            ("-0", Some(false)),
            ("1", Some(true)),
            ("2", Some(true)),
            ("-1", Some(true)),
            (r#""false""#, Some(false)),
            (r#"" false ""#, Some(false)),
            (r#""True""#, Some(true)),
            (r#""TRUE""#, Some(true)),
            (r#""False""#, Some(false)),
            (r#""FALSE""#, Some(false)),
            (r#""""#, None),
            (r#""   ""#, Some(false)),
            ("null", None),
        ];
        for (value, expected) in cases {
            assert_eq!(boolean(value), Ok(expected), "{value}");
        }
        for value in [r#""yes""#, r#""tRuE""#, "1.5", "[true]", "{}"] {
            assert!(boolean(value).is_err(), "{value}");
        }
    }

    #[test]
    fn enumeration_follows_jackson() {
        let cases = [
            (r#""ADMIN""#, Some(UserRole::Admin)),
            (r#"" USER""#, Some(UserRole::User)),
            (r#""USER ""#, Some(UserRole::User)),
            ("0", Some(UserRole::Admin)),
            ("2", Some(UserRole::User)),
            (r#""2""#, Some(UserRole::User)),
            (r#"" 1 ""#, Some(UserRole::Manager)),
            ("null", None),
        ];
        for (value, expected) in cases {
            assert_eq!(role(value), Ok(expected), "{value}");
        }
        for value in [
            "3",
            "-1",
            "1.0",
            r#""3""#,
            r#""-1""#,
            r#""""#,
            r#""   ""#,
            r#""admin""#,
            "true",
            "[0]",
        ] {
            assert!(role(value).is_err(), "{value}");
        }
    }

    #[test]
    fn java_trim_removes_only_control_and_space() {
        assert_eq!(java_trim(" \t\n x \u{1F}"), "x");
        assert_eq!(java_trim("\u{3000}x\u{3000}"), "\u{3000}x\u{3000}");
    }

    #[test]
    fn error_message_names_the_field() {
        assert_eq!(
            int(r#""abc""#).unwrap_err().to_string(),
            "JSON の形式または型が正しくありません: v: abc"
        );
    }
}
