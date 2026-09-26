//! Java / Hibernate Validator と同じ意味の判定関数。

/// Java の `String.length()` (UTF-16 のコード単位数)。`@Size` と Email のローカル部の長さに使う。
pub fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

/// Java の `Character.isWhitespace(int)`。
///
/// Unicode の空白 (Zs / Zl / Zp) のうち改行を禁止する空白 (U+00A0, U+2007, U+202F) を除いたものと、
/// 制御文字 U+0009〜U+000D, U+001C〜U+001F。Rust の `char::is_whitespace` とは範囲が異なる。
pub fn is_java_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | '\u{001C}'..='\u{001F}'
            | '\u{0020}'
            | '\u{1680}'
            | '\u{2000}'..='\u{2006}'
            | '\u{2008}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{205F}'
            | '\u{3000}'
    )
}

/// Java の `String.isBlank()` (Hibernate Validator の `@NotBlank` の判定)。
/// 全角スペース (U+3000) だけの文字列も空白とみなす。
pub fn is_java_blank(value: &str) -> bool {
    value.chars().all(is_java_whitespace)
}

/// Java の正規表現で `.` が一致しない行終端文字。
fn is_java_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// パスワードの複雑性。Java 版の
/// `@Pattern(regexp = "^(?=.*[a-z])(?=.*[A-Z])(?=.*\\d)(?=.*[^a-zA-Z\\d]).+$")` と同じ判定。
///
/// Rust の regex クレートは先読みに対応しないため手書きする。Java の `\d` は既定で `[0-9]`、
/// `.` は行終端文字に一致しないので、行終端文字を含む文字列は不一致になる。
pub fn matches_password_complexity(value: &str) -> bool {
    !value.is_empty()
        && !value.chars().any(is_java_line_terminator)
        && value.chars().any(|c| c.is_ascii_lowercase())
        && value.chars().any(|c| c.is_ascii_uppercase())
        && value.chars().any(|c| c.is_ascii_digit())
        && value.chars().any(|c| !c.is_ascii_alphanumeric())
}

/// Java 版の `@Pattern` の regexp (デフォルトメッセージの差し込み用)。
pub const PASSWORD_COMPLEXITY_REGEXP: &str = r"^(?=.*[a-z])(?=.*[A-Z])(?=.*\d)(?=.*[^a-zA-Z\d]).+$";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_len_counts_surrogate_pairs_as_two() {
        assert_eq!(utf16_len(""), 0);
        assert_eq!(utf16_len("abc"), 3);
        assert_eq!(utf16_len("日本語"), 3);
        assert_eq!(utf16_len("😀"), 2);
    }

    #[test]
    fn java_whitespace_matches_character_is_whitespace() {
        for c in [
            '\t', '\n', '\u{000B}', '\u{000C}', '\r', '\u{001C}', '\u{001F}', ' ', '\u{1680}', '\u{2000}', '\u{2006}',
            '\u{2008}', '\u{200A}', '\u{2028}', '\u{2029}', '\u{205F}', '\u{3000}',
        ] {
            assert!(is_java_whitespace(c), "{c:?}");
        }
        // Rust の is_whitespace では空白だが Java では空白でないもの
        for c in [
            '\u{0085}', '\u{00A0}', '\u{2007}', '\u{202F}', 'a', '\u{0008}', '\u{200B}',
        ] {
            assert!(!is_java_whitespace(c), "{c:?}");
        }
    }

    #[test]
    fn java_blank() {
        assert!(is_java_blank(""));
        assert!(is_java_blank(" \t\n"));
        assert!(is_java_blank("\u{3000}"));
        assert!(!is_java_blank("\u{00A0}"));
        assert!(!is_java_blank(" a "));
    }

    #[test]
    fn password_complexity() {
        assert!(matches_password_complexity("Password1!"));
        assert!(matches_password_complexity("aA1 "));
        assert!(matches_password_complexity("aA1あ"));
        assert!(!matches_password_complexity(""));
        assert!(!matches_password_complexity("password1!"));
        assert!(!matches_password_complexity("PASSWORD1!"));
        assert!(!matches_password_complexity("Password!!"));
        assert!(!matches_password_complexity("Password11"));
        // 全角数字は \d に含まれない
        assert!(!matches_password_complexity("Password１!"));
        for terminator in ['\n', '\r', '\u{0085}', '\u{2028}', '\u{2029}'] {
            assert!(!matches_password_complexity(&format!("Password1!{terminator}")));
        }
    }
}
