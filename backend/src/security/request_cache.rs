//! 未認証で拒否したリクエストに対して、Spring Security の RequestCache がセッションを作るかどうかの判定。
//!
//! Spring は「ログイン後に元のページへ戻す」ためにリクエストをセッションに保存し、その際にセッションを作る
//! (JSESSIONID が発行される)。保存するのは次の条件をすべて満たすとき (実機で確認済み):
//! - GET (HEAD は含まない)
//! - パスの最後の要素が `favicon.*` でない
//! - `X-Requested-With: XMLHttpRequest` でない
//! - Accept のどの型も application/json・multipart/form-data・text/event-stream と互換でない
//!   (`*/*` はパラメーター付きでも無視。解析できない Accept は互換なし扱い)

use axum::http::{HeaderMap, Method, header};

const NON_SAVED_MEDIA_TYPES: [(&str, &str); 3] = [
    ("application", "json"),
    ("multipart", "form-data"),
    ("text", "event-stream"),
];

pub fn should_save_request(method: &Method, path: &str, headers: &HeaderMap) -> bool {
    method == Method::GET
        && !is_favicon(path)
        && headers.get("X-Requested-With").is_none_or(|v| v != "XMLHttpRequest")
        && !accepts_non_saved_media_type(headers)
}

fn is_favicon(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|last| last.starts_with("favicon."))
}

fn accepts_non_saved_media_type(headers: &HeaderMap) -> bool {
    let Some(media_types) = parse_accept(headers) else {
        return false;
    };
    media_types
        .iter()
        .filter(|(ty, subtype)| !(ty == "*" && subtype == "*"))
        .any(|(ty, subtype)| {
            NON_SAVED_MEDIA_TYPES
                .iter()
                .any(|(target_ty, target_subtype)| is_compatible(target_ty, target_subtype, ty, subtype))
        })
}

/// Accept ヘッダーを (type, subtype) の一覧にする (小文字化、パラメーターは捨てる)。
/// 1 つでも形式が正しくない型があれば `None` (Spring は例外にして「一致しない」とみなす)。
fn parse_accept(headers: &HeaderMap) -> Option<Vec<(String, String)>> {
    let mut result = Vec::new();
    for value in headers.get_all(header::ACCEPT) {
        let value = value.to_str().ok()?;
        for item in value.split(',') {
            let media_type = item.split(';').next().unwrap_or_default().trim();
            if media_type.is_empty() {
                continue;
            }
            let (ty, subtype) = media_type.split_once('/')?;
            if ty.is_empty() || subtype.is_empty() {
                return None;
            }
            result.push((ty.to_ascii_lowercase(), subtype.to_ascii_lowercase()));
        }
    }
    Some(result)
}

/// Spring の `MimeType#isCompatibleWith` (ワイルドカードと `*+json` のような接尾辞を考慮する)。
fn is_compatible(ty: &str, subtype: &str, other_ty: &str, other_subtype: &str) -> bool {
    if ty == "*" || other_ty == "*" {
        return true;
    }
    if ty != other_ty {
        return false;
    }
    if subtype == other_subtype || subtype == "*" || other_subtype == "*" {
        return true;
    }
    let suffix = |s: &str| s.strip_prefix("*+").map(str::to_owned);
    match (suffix(subtype), suffix(other_subtype)) {
        (Some(s), _) => s == other_subtype || other_subtype.rsplit_once('+').is_some_and(|(_, o)| o == s),
        (None, Some(o)) => o == subtype || subtype.rsplit_once('+').is_some_and(|(_, s)| s == o),
        (None, None) => false,
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn with_accept(accept: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(accept) = accept {
            headers.insert(header::ACCEPT, HeaderValue::from_str(accept).unwrap());
        }
        headers
    }

    #[test]
    fn matches_observed_java_behavior() {
        // 実機 (Java 版) で確認した結果: true = JSESSIONID が発行された
        let cases = [
            (Some("*/*"), true),
            (None, true),
            (Some("*/*;q=0.8"), true),
            (Some("application/json"), false),
            (Some("application/json;charset=UTF-8"), false),
            (Some("text/html, application/json"), false),
            (Some("application/json, */*"), false),
            (Some("application/*"), false),
            (Some("text/*"), false),
            (Some("application/*+json"), false),
            (Some("application/problem+json"), true),
            (Some("TEXT/HTML, APPLICATION/JSON"), false),
            (Some("text/event-stream"), false),
            (Some("multipart/form-data"), false),
            (Some("text/html;q=0.9, image/*"), true),
            (Some("invalid"), true),
        ];
        for (accept, expected) in cases {
            assert_eq!(
                should_save_request(&Method::GET, "/api/v1/auth/me", &with_accept(accept)),
                expected,
                "{accept:?}"
            );
        }
    }

    #[test]
    fn only_get_non_favicon_non_xhr_requests_are_saved() {
        let headers = with_accept(None);
        assert!(!should_save_request(&Method::HEAD, "/api/v1/auth/me", &headers));
        assert!(!should_save_request(&Method::POST, "/api/v1/auth/me", &headers));
        assert!(!should_save_request(&Method::GET, "/favicon.ico", &headers));
        assert!(!should_save_request(&Method::GET, "/img/favicon.png", &headers));
        let mut xhr = HeaderMap::new();
        xhr.insert("X-Requested-With", HeaderValue::from_static("XMLHttpRequest"));
        assert!(!should_save_request(&Method::GET, "/api/v1/auth/me", &xhr));
        xhr.insert("X-Requested-With", HeaderValue::from_static("other"));
        assert!(should_save_request(&Method::GET, "/api/v1/auth/me", &xhr));
    }

    #[test]
    fn parse_accept_edge_cases() {
        assert_eq!(parse_accept(&with_accept(Some("a/b, , c/d;q=1"))).unwrap().len(), 2);
        assert_eq!(parse_accept(&with_accept(Some("/json"))), None);
        assert_eq!(parse_accept(&with_accept(Some("application/"))), None);
        let mut non_utf8 = HeaderMap::new();
        non_utf8.insert(header::ACCEPT, HeaderValue::from_bytes(b"\xff").unwrap());
        assert_eq!(parse_accept(&non_utf8), None);
    }

    #[test]
    fn compatibility_rules() {
        assert!(is_compatible("application", "json", "*", "json"));
        assert!(!is_compatible("application", "json", "text", "json"));
        assert!(is_compatible("application", "*+json", "application", "json"));
        assert!(is_compatible("application", "*+json", "application", "problem+json"));
        assert!(!is_compatible("application", "*+json", "application", "xml"));
        assert!(is_compatible("application", "json", "application", "*+json"));
        assert!(is_compatible("application", "problem+json", "application", "*+json"));
        assert!(!is_compatible("application", "xml", "application", "*+json"));
        assert!(!is_compatible("application", "json", "application", "problem+json"));
    }
}
