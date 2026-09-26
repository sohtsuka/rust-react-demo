//! Hibernate Validator 9.0.1 の `@Email` (`AbstractEmailValidator` / `DomainNameUtil`) の移植。

use std::sync::LazyLock;

use regex::Regex;

use super::rules::utf16_len;

const MAX_LOCAL_PART_LENGTH: usize = 64;
const MAX_DOMAIN_PART_LENGTH: usize = 255;
const MAX_LABEL_LENGTH: usize = 63;

// Java 版は Pattern.CASE_INSENSITIVE でコンパイルしている。
// 文字クラスは Hibernate の定数をそのまま写し、Rust の文字クラスで特別な意味を持つ記号はエスケープした。
const LOCAL_PART_ATOM: &str = r"[a-z0-9!#$%\&'*+/=?^_`{|}\~\x{80}-\x{FFFF}\-]";
const LOCAL_PART_INSIDE_QUOTES_ATOM: &str =
    r#"(?:[a-z0-9!#$%\&'*.(),<>\[\]:;  @+/=?^_`{|}\~\x{80}-\x{FFFF}\-]|\\\\|\\")"#;
const DOMAIN_CHARS_WITHOUT_DASH: &str = r"[a-z\x{80}-\x{FFFF}0-9!#$%\&'*+/=?^_`{|}\~]";
const IP_V6_DOMAIN: &str = r"(?:(?:[0-9a-fA-F]{1,4}:){7,7}[0-9a-fA-F]{1,4}|(?:[0-9a-fA-F]{1,4}:){1,7}:|(?:[0-9a-fA-F]{1,4}:){1,6}:[0-9a-fA-F]{1,4}|(?:[0-9a-fA-F]{1,4}:){1,5}(?::[0-9a-fA-F]{1,4}){1,2}|(?:[0-9a-fA-F]{1,4}:){1,4}(?::[0-9a-fA-F]{1,4}){1,3}|(?:[0-9a-fA-F]{1,4}:){1,3}(?::[0-9a-fA-F]{1,4}){1,4}|(?:[0-9a-fA-F]{1,4}:){1,2}(?::[0-9a-fA-F]{1,4}){1,5}|[0-9a-fA-F]{1,4}:(?:(?::[0-9a-fA-F]{1,4}){1,6})|:(?:(?::[0-9a-fA-F]{1,4}){1,7}|:)|fe80:(?::[0-9a-fA-F]{0,4}){0,4}%[0-9a-zA-Z]{1,}|::(?:ffff(:0{1,4}){0,1}:){0,1}(?:(?:25[0-5]|(?:2[0-4]|1{0,1}[0-9]){0,1}[0-9])\.){3,3}(?:25[0-5]|(?:2[0-4]|1{0,1}[0-9]){0,1}[0-9])|(?:[0-9a-fA-F]{1,4}:){1,4}:(?:(?:25[0-5]|(?:2[0-4]|1{0,1}[0-9]){0,1}[0-9])\.){3,3}(?:25[0-5]|(?:2[0-4]|1{0,1}[0-9]){0,1}[0-9]))";

#[allow(clippy::expect_used)] // 固定の正規表現。テストで必ず評価される
static LOCAL_PART_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    let word = format!(r#"(?:{LOCAL_PART_ATOM}+|"{LOCAL_PART_INSIDE_QUOTES_ATOM}+")"#);
    Regex::new(&format!(r"(?i)^{word}(?:\.{word})*$")).expect("local part pattern")
});

#[allow(clippy::expect_used)] // 固定の正規表現。テストで必ず評価される
static EMAIL_DOMAIN_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    // Java 版は所有量指定子 (++ / *+) を使うが、ラベル文字・'-'・'.' が重ならないため
    // バックトラックの有無で一致する文字列は変わらない
    let label = format!(r"{DOMAIN_CHARS_WITHOUT_DASH}+(?:-+{DOMAIN_CHARS_WITHOUT_DASH}+)*");
    let domain = format!(r"{label}(?:\.{label})*");
    let ip = r"\[[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\]";
    Regex::new(&format!(r"(?i)^(?:{domain}|{ip}|\[IPv6:{IP_V6_DOMAIN}\])$")).expect("email domain pattern")
});

/// `@Email` の判定。null (呼び出し側) と空文字は有効。
pub fn is_valid_email(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let Some(split) = value.rfind('@') else {
        return false;
    };
    is_valid_local_part(&value[..split]) && is_valid_domain(&value[split + 1..])
}

fn is_valid_local_part(local: &str) -> bool {
    utf16_len(local) <= MAX_LOCAL_PART_LENGTH && LOCAL_PART_PATTERN.is_match(local)
}

/// `DomainNameUtil.isValidEmailDomainAddress`
fn is_valid_domain(domain: &str) -> bool {
    if domain.ends_with('.') {
        return false;
    }
    let Some(ascii) = idn_to_ascii(domain) else {
        return false;
    };
    // 正規表現は IDN 変換前の文字列に対して適用する (Java 版と同じ)
    utf16_len(&ascii) <= MAX_DOMAIN_PART_LENGTH && EMAIL_DOMAIN_PATTERN.is_match(domain)
}

/// `java.net.IDN.toASCII(input, 0)` (IDNA2003、AllowUnassigned・UseSTD3ASCIIRules なし)。
/// Java で `IllegalArgumentException` になる入力は `None`。
fn idn_to_ascii(input: &str) -> Option<String> {
    let is_separator = |c: char| matches!(c, '.' | '\u{3002}' | '\u{FF0E}' | '\u{FF61}');
    let mut chars = input.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && is_separator(c)
    {
        return Some(".".to_owned());
    }

    let mut out = String::new();
    let mut rest = input;
    while !rest.is_empty() {
        let (label, next) = match rest.char_indices().find(|&(_, c)| is_separator(c)) {
            Some((index, separator)) => (&rest[..index], Some(&rest[index + separator.len_utf8()..])),
            None => (rest, None),
        };
        out.push_str(&label_to_ascii(label)?);
        match next {
            Some(next) => {
                out.push('.');
                rest = next;
            }
            None => break,
        }
    }
    Some(out)
}

/// `IDN.toASCIIInternal`
fn label_to_ascii(label: &str) -> Option<String> {
    let is_ascii = label.is_ascii();
    let mut dest = if is_ascii {
        label.to_owned()
    } else {
        // nameprep (RFC 3491)。未割り当て文字・禁止文字・双方向文字の規則違反はエラー
        stringprep::nameprep(label).ok()?.into_owned()
    };
    if dest.is_empty() {
        return None;
    }
    if !is_ascii && !dest.is_ascii() {
        if dest.get(..4).is_some_and(|prefix| prefix.eq_ignore_ascii_case("xn--")) {
            return None;
        }
        dest = format!("xn--{}", idna::punycode::encode_str(&dest)?.to_ascii_lowercase());
    }
    (dest.len() <= MAX_LABEL_LENGTH).then_some(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_common_addresses() {
        for email in [
            "",
            "admin@example.com",
            "first.last+tag@sub.example.co.jp",
            "USER@EXAMPLE.COM",
            "a@b",
            "a@localhost",
            "\"quoted local\"@example.com",
            r#""a\"b\\c"@example.com"#,
            "a@[192.168.0.1]",
            "a@[IPv6:2001:db8::1]",
            "a@[ipv6:::1]",
            "ユーザー@例え.jp",
            "a@example。com",
            "a@a-b--c.com",
        ] {
            assert!(is_valid_email(email), "{email}");
        }
    }

    #[test]
    fn rejects_invalid_addresses() {
        for email in [
            "plain",
            "a@",
            "@example.com",
            "a@example.com.",
            "a@.example.com",
            "a@example..com",
            "a@-example.com",
            "a@example-.com",
            "a..b@example.com",
            ".a@example.com",
            "a b@example.com",
            "a@exa mple.com",
            "😀@example.com",
            "a@[300.1.1.1.1]",
            "a@[IPv6:zz::1]",
        ] {
            assert!(!is_valid_email(email), "{email}");
        }
    }

    #[test]
    fn local_part_is_limited_to_64_utf16_units() {
        assert!(is_valid_email(&format!("{}@example.com", "a".repeat(64))));
        assert!(!is_valid_email(&format!("{}@example.com", "a".repeat(65))));
        assert!(is_valid_email(&format!("{}@example.com", "あ".repeat(64))));
    }

    #[test]
    fn domain_labels_and_total_length_are_limited() {
        let label63 = "a".repeat(63);
        assert!(is_valid_email(&format!("a@{label63}.com")));
        assert!(!is_valid_email(&format!("a@{}.com", "a".repeat(64))));
        let long_domain = [label63.as_str(); 4].join(".");
        assert_eq!(long_domain.len(), 255);
        assert!(is_valid_email(&format!("a@{long_domain}")));
        assert!(!is_valid_email(&format!("a@{long_domain}a")));
    }

    #[test]
    fn idn_to_ascii_follows_java() {
        assert_eq!(idn_to_ascii("."), Some(".".into()));
        assert_eq!(idn_to_ascii("。"), Some(".".into()));
        assert_eq!(idn_to_ascii(""), Some(String::new()));
        assert_eq!(idn_to_ascii("Example.COM"), Some("Example.COM".into()));
        assert_eq!(idn_to_ascii("例え.jp"), Some("xn--r8jz45g.jp".into()));
        assert_eq!(idn_to_ascii("例え。jp"), Some("xn--r8jz45g.jp".into()));
        // 末尾の区切りはそのまま残る
        assert_eq!(idn_to_ascii("a．"), Some("a.".into()));
        // 空ラベルはエラー
        assert_eq!(idn_to_ascii("a..b"), None);
        assert_eq!(idn_to_ascii(".a"), None);
        // nameprep で ASCII になるラベル (全角英字)
        assert_eq!(idn_to_ascii("ＥＸＡＭＰＬＥ.com"), Some("example.com".into()));
        // nameprep で空になるラベル (U+00AD SOFT HYPHEN は削除される)
        assert_eq!(idn_to_ascii("\u{00AD}.com"), None);
        // 禁止文字 (私用領域)
        assert_eq!(idn_to_ascii("\u{E000}.com"), None);
        // ACE 接頭辞で始まる非 ASCII ラベル
        assert_eq!(idn_to_ascii("xn--あ.com"), None);
        // punycode 変換後に 63 文字を超えるラベル (近い文字は圧縮されるため離れた漢字を並べる)
        let kanji = |n: u32| -> String { (0..n).filter_map(|i| char::from_u32(0x4E00 + i * 97)).collect() };
        assert_eq!(idn_to_ascii(&kanji(30)), None);
        assert!(idn_to_ascii(&kanji(10)).is_some());
        // punycode のオーバーフロー (Java でも ParseException → IllegalArgumentException)
        assert_eq!(idn_to_ascii(&format!("{}\u{20000}", "a".repeat(40_000))), None);
    }
}
