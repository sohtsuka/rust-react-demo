//! メッセージの言語 (Java のロケールに相当)。

/// バリデーションメッセージの言語。Hibernate Validator のメッセージのうち日本語・英語のみを持つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    Ja,
    En,
}

impl Locale {
    /// ロケール文字列 (`ja`, `ja_JP.UTF-8`, `en-US` など) の言語部分から判定する。
    /// 日本語・英語以外は `None`。
    pub fn from_tag(tag: &str) -> Option<Self> {
        let language = tag.split(['_', '-', '.', '@']).next().unwrap_or_default();
        if language.eq_ignore_ascii_case("ja") {
            Some(Self::Ja)
        } else if language.eq_ignore_ascii_case("en") {
            Some(Self::En)
        } else {
            None
        }
    }

    /// システムロケール (Unix では LC_ALL → LC_MESSAGES → LANG) から既定の言語を決める。
    /// 日本語以外 (`C` / `POSIX`、未設定を含む) は英語。JVM も `LANG=C` では英語になる。
    pub fn from_system(system_locale: Option<&str>) -> Self {
        match system_locale.and_then(Self::from_tag) {
            Some(Self::Ja) => Self::Ja,
            _ => Self::En,
        }
    }

    /// Accept-Language ヘッダーから言語を決める。
    ///
    /// Tomcat の `request.getLocale()` と同様に、品質値 (q) が最も高いもの
    /// (同値なら先に書かれたもの) を 1 つ選ぶ。それが日本語・英語以外、またはヘッダーが無い場合は
    /// `default` を使う (Java でも Hibernate のバンドルが見つからなければ JVM の既定ロケールになる)。
    pub fn from_accept_language(header: Option<&str>, default: Self) -> Self {
        let Some(header) = header else {
            return default;
        };
        let mut best: Option<(&str, f32)> = None;
        for item in header.split(',') {
            let mut parts = item.split(';');
            let tag = parts.next().unwrap_or_default().trim();
            if tag.is_empty() {
                continue;
            }
            let quality = parts
                .filter_map(|p| p.trim().strip_prefix("q="))
                .find_map(|q| q.trim().parse::<f32>().ok())
                .unwrap_or(1.0);
            if quality <= 0.0 {
                continue;
            }
            if best.is_none_or(|(_, q)| quality > q) {
                best = Some((tag, quality));
            }
        }
        best.and_then(|(tag, _)| Self::from_tag(tag)).unwrap_or(default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_tag_reads_language_part() {
        assert_eq!(Locale::from_tag("ja"), Some(Locale::Ja));
        assert_eq!(Locale::from_tag("ja_JP.UTF-8"), Some(Locale::Ja));
        assert_eq!(Locale::from_tag("JA-jp"), Some(Locale::Ja));
        assert_eq!(Locale::from_tag("en-US"), Some(Locale::En));
        assert_eq!(Locale::from_tag("en_US@euro"), Some(Locale::En));
        assert_eq!(Locale::from_tag("de_DE"), None);
        assert_eq!(Locale::from_tag("C"), None);
        assert_eq!(Locale::from_tag(""), None);
    }

    #[test]
    fn from_system_defaults_to_english_unless_japanese() {
        assert_eq!(Locale::from_system(Some("ja_JP.UTF-8")), Locale::Ja);
        assert_eq!(Locale::from_system(Some("en_US.UTF-8")), Locale::En);
        assert_eq!(Locale::from_system(Some("C")), Locale::En);
        assert_eq!(Locale::from_system(Some("de_DE")), Locale::En);
        assert_eq!(Locale::from_system(None), Locale::En);
    }

    #[test]
    fn from_accept_language_uses_default_without_header() {
        assert_eq!(Locale::from_accept_language(None, Locale::Ja), Locale::Ja);
        assert_eq!(Locale::from_accept_language(None, Locale::En), Locale::En);
    }

    #[test]
    fn from_accept_language_picks_highest_quality() {
        assert_eq!(Locale::from_accept_language(Some("en"), Locale::Ja), Locale::En);
        assert_eq!(
            Locale::from_accept_language(Some("ja,en;q=0.9"), Locale::En),
            Locale::Ja
        );
        assert_eq!(
            Locale::from_accept_language(Some("en;q=0.5, ja;q=0.8"), Locale::En),
            Locale::Ja
        );
        // 同じ q なら先に書かれたもの
        assert_eq!(Locale::from_accept_language(Some("en-US, ja"), Locale::Ja), Locale::En);
        // q=0 は除外
        assert_eq!(
            Locale::from_accept_language(Some("ja;q=0, en;q=0.1"), Locale::Ja),
            Locale::En
        );
        // 解析できない q は 1.0 扱い
        assert_eq!(
            Locale::from_accept_language(Some("de;q=0.9, en;q=abc"), Locale::Ja),
            Locale::En
        );
    }

    #[test]
    fn from_accept_language_falls_back_for_unsupported_or_empty() {
        // 最優先が日英以外なら (2 番目に日英があっても) 既定値
        assert_eq!(
            Locale::from_accept_language(Some("de, en;q=0.9"), Locale::Ja),
            Locale::Ja
        );
        assert_eq!(Locale::from_accept_language(Some("*"), Locale::En), Locale::En);
        assert_eq!(Locale::from_accept_language(Some(""), Locale::Ja), Locale::Ja);
        assert_eq!(Locale::from_accept_language(Some(" , ;q=1"), Locale::En), Locale::En);
        assert_eq!(Locale::from_accept_language(Some("en;q=0"), Locale::Ja), Locale::Ja);
    }
}
