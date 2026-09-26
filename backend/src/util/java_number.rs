//! Java の整数の解析 (`Integer.parseInt` / `Long.parseLong` / `Integer.decode`) と、
//! Spring の `NumberUtils.parseNumber` (クエリ・パスパラメーターの変換) の再現。

use crate::util::validation::rules::is_java_whitespace;

/// Unicode の 10 進数字の各ブロックの「0」 (JDK 25 の `Character.digit(char, 10)` のうち BMP 内のもの)。
/// `parseInt` は UTF-16 の 1 文字ずつ判定するため、BMP 外の数字は受け付けない。
const DIGIT_ZEROS: [u32; 37] = [
    0x0030, 0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0DE6,
    0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40,
    0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10,
];

/// `Character.digit(c, radix)` (radix は 10 か 16)。16 進では英字 a-f (全角を含む) も使う。
fn java_digit(c: char, radix: u32) -> Option<u32> {
    let cp = u32::from(c);
    if let Some(&zero) = DIGIT_ZEROS.iter().find(|&&zero| (zero..zero + 10).contains(&cp)) {
        return Some(cp - zero);
    }
    if radix != 16 {
        return None;
    }
    match c {
        'a'..='f' | 'A'..='F' => c.to_digit(16),
        '\u{FF21}'..='\u{FF26}' => Some(cp - 0xFF21 + 10),
        '\u{FF41}'..='\u{FF46}' => Some(cp - 0xFF41 + 10),
        _ => None,
    }
}

/// `Long.parseLong(text, radix)` を i64 の範囲で行い、`min..=max` に収まらなければ None。
fn parse_java_integer(text: &str, radix: u32, min: i64, max: i64) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    if digits.is_empty() {
        return None;
    }
    // 負の側で累積すると i64::MIN もあふれずに扱える
    let mut value: i128 = 0;
    for c in digits.chars() {
        value = value * i128::from(radix) - i128::from(java_digit(c, radix)?);
        if value < i128::from(min) - 1 {
            return None;
        }
    }
    let value = if negative { value } else { -value };
    i64::try_from(value).ok().filter(|v| (min..=max).contains(v))
}

/// `Integer.parseInt(text)`。
pub fn parse_int(text: &str) -> Option<i32> {
    parse_java_integer(text, 10, i64::from(i32::MIN), i64::from(i32::MAX)).and_then(|v| i32::try_from(v).ok())
}

/// `Integer.decode` / `Long.decode` (符号の後に `0x` / `0X` / `#` があれば 16 進)。
/// `NumberUtils` は符号 `-` の後の `0x` / `#` だけを 16 進とみなし、それ以外は 10 進で解析する。
fn spring_parse(text: &str, min: i64, max: i64) -> Option<i64> {
    let trimmed: String = text.chars().filter(|&c| !is_java_whitespace(c)).collect();
    let (sign, rest) = match trimmed.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", trimmed.as_str()),
    };
    let hex = ["0x", "0X", "#"].iter().find_map(|prefix| rest.strip_prefix(prefix));
    match hex {
        // decode は 16 進の数字の前に符号があると不可
        Some(digits) if digits.starts_with(['-', '+']) => None,
        Some(digits) => parse_java_integer(&format!("{sign}{digits}"), 16, min, max),
        None => parse_java_integer(&trimmed, 10, min, max),
    }
}

/// Spring の `NumberUtils.parseNumber(text, Integer.class)` (クエリパラメーターの int 変換)。
pub fn spring_parse_int(text: &str) -> Option<i32> {
    spring_parse(text, i64::from(i32::MIN), i64::from(i32::MAX)).and_then(|v| i32::try_from(v).ok())
}

/// Spring の `NumberUtils.parseNumber(text, Long.class)` (パスパラメーターの long 変換)。
pub fn spring_parse_long(text: &str) -> Option<i64> {
    spring_parse(text, i64::MIN, i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_int_like_java() {
        for (text, expected) in [
            ("0", Some(0)),
            ("+3", Some(3)),
            ("-12", Some(-12)),
            ("٣", Some(3)),
            ("１２", Some(12)),
            ("2147483647", Some(i32::MAX)),
            ("-2147483648", Some(i32::MIN)),
            ("2147483648", None),
            ("-2147483649", None),
            ("99999999999999999999999", None),
            ("", None),
            ("-", None),
            ("+", None),
            ("1a", None),
            ("😀", None),
            ("a", None),
        ] {
            assert_eq!(parse_int(text), expected, "{text}");
        }
    }

    #[test]
    fn spring_parse_int_matches_observed_java_behavior() {
        // Java 版の実機で確認した結果 (§6.4.6)
        for (text, expected) in [
            ("2", Some(2)),
            (" 2", Some(2)),
            (" 1 2", Some(12)),
            ("1 ", Some(1)),
            ("\u{3000}1", Some(1)),
            ("+1", Some(1)),
            ("0x1", Some(1)),
            ("0X1f", Some(31)),
            ("#1", Some(1)),
            ("-0x1", Some(-1)),
            ("0xＦ", Some(15)),
            ("0xｆ", Some(15)),
            ("010", Some(10)),
            ("١", Some(1)),
            ("１", Some(1)),
            ("-0x80000000", Some(i32::MIN)),
            ("1.0", None),
            ("2147483648", None),
            ("0x80000000", None),
            ("+0x1", None),
            ("0x-1", None),
            ("0x+1", None),
            ("0xg", None),
            ("0x", None),
            ("abc", None),
            ("", None),
        ] {
            assert_eq!(spring_parse_int(text), expected, "{text:?}");
        }
    }

    #[test]
    fn spring_parse_long_accepts_long_range() {
        assert_eq!(spring_parse_long("9223372036854775807"), Some(i64::MAX));
        assert_eq!(spring_parse_long("-9223372036854775808"), Some(i64::MIN));
        assert_eq!(spring_parse_long("9223372036854775808"), None);
        assert_eq!(spring_parse_long("0x7fffffffffffffff"), Some(i64::MAX));
        assert_eq!(spring_parse_long("1 "), Some(1));
        assert_eq!(spring_parse_long("1.0"), None);
    }
}
