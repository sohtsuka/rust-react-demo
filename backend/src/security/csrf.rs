//! CSRF 対策 (Spring Security の `CookieCsrfTokenRepository.withHttpOnlyFalse()` +
//! `CsrfTokenRequestAttributeHandler` + Java 版の CsrfCookieFilter 相当)。
//!
//! - トークンは Cookie `XSRF-TOKEN` で渡し、リクエストに無ければ新しく作って Set-Cookie する
//! - GET / HEAD / OPTIONS / TRACE 以外は、ヘッダー `X-XSRF-TOKEN` (無ければクエリ `_csrf`) が
//!   Cookie のトークンと一致する必要がある。`/api/v1/auth/login` は対象外

use axum::http::{HeaderMap, HeaderValue, Method, Uri};
use subtle::ConstantTimeEq;

pub const CSRF_COOKIE: &str = "XSRF-TOKEN";
pub const CSRF_HEADER: &str = "X-XSRF-TOKEN";
const CSRF_PARAMETER: &str = "_csrf";
const LOGIN_PATH: &str = "/api/v1/auth/login";

/// リクエストの Cookie から値を取り出す (同名が複数あれば最初のもの。空の値は無いものとみなす)。
pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
        .filter(|value| !value.is_empty())
}

/// 新しいトークン (UUID v4)。
pub fn new_token() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// トークンの Set-Cookie 値。Spring の既定どおり HttpOnly・SameSite は付けない。
/// Secure はリクエストが HTTPS のときだけ付く仕様だが、このサーバーは HTTP で待ち受けるため付かない。
#[allow(clippy::expect_used)] // UUID は英数字と '-' のみなので必ずヘッダー値として有効
pub fn token_cookie(token: &str) -> HeaderValue {
    HeaderValue::from_str(&format!("{CSRF_COOKIE}={token}; Path=/")).expect("CSRF Cookie")
}

/// CSRF の検証が必要なリクエストか。
pub fn requires_protection(method: &Method, path: &str) -> bool {
    let safe = [Method::GET, Method::HEAD, Method::OPTIONS, Method::TRACE].contains(method);
    !safe && path != LOGIN_PATH
}

/// リクエストが送ってきたトークン (ヘッダー優先、無ければクエリパラメーター)。
fn submitted_token(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    if let Some(value) = headers.get(CSRF_HEADER) {
        return Some(String::from_utf8_lossy(value.as_bytes()).into_owned());
    }
    form_urlencoded::parse(uri.query()?.as_bytes())
        .find(|(key, _)| key == CSRF_PARAMETER)
        .map(|(_, value)| value.into_owned())
}

/// 送られたトークンが期待値と一致するか (定数時間で比較)。
pub fn is_valid(headers: &HeaderMap, uri: &Uri, expected: &str) -> bool {
    submitted_token(headers, uri).is_some_and(|actual| actual.as_bytes().ct_eq(expected.as_bytes()).into())
}

#[cfg(test)]
mod tests {
    use axum::http::header::COOKIE;

    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(
                axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        map
    }

    #[test]
    fn cookie_value_parses_cookie_headers() {
        let h = headers(&[
            (COOKIE.as_str(), "a=1; XSRF-TOKEN=tok; b=2"),
            (COOKIE.as_str(), "XSRF-TOKEN=second"),
        ]);
        assert_eq!(cookie_value(&h, CSRF_COOKIE).as_deref(), Some("tok"));
        assert_eq!(cookie_value(&h, "b").as_deref(), Some("2"));
        assert_eq!(cookie_value(&h, "missing"), None);
        assert_eq!(
            cookie_value(&headers(&[(COOKIE.as_str(), "XSRF-TOKEN=")]), CSRF_COOKIE),
            None
        );
        assert_eq!(
            cookie_value(&headers(&[(COOKIE.as_str(), "novalue")]), CSRF_COOKIE),
            None
        );
        assert_eq!(cookie_value(&HeaderMap::new(), CSRF_COOKIE), None);
        let mut non_utf8 = HeaderMap::new();
        non_utf8.insert(COOKIE, HeaderValue::from_bytes(b"XSRF-TOKEN=\xff").unwrap());
        assert_eq!(cookie_value(&non_utf8, CSRF_COOKIE), None);
    }

    #[test]
    fn token_and_cookie_format() {
        let token = new_token();
        assert_eq!(token.len(), 36);
        assert_ne!(new_token(), token);
        assert_eq!(token_cookie("abc"), "XSRF-TOKEN=abc; Path=/");
    }

    #[test]
    fn protection_applies_to_unsafe_methods_except_login() {
        for method in [Method::GET, Method::HEAD, Method::OPTIONS, Method::TRACE] {
            assert!(!requires_protection(&method, "/api/v1/auth/logout"));
        }
        for method in [Method::POST, Method::PUT, Method::DELETE, Method::PATCH] {
            assert!(requires_protection(&method, "/api/v1/auth/logout"));
        }
        assert!(!requires_protection(&Method::POST, "/api/v1/auth/login"));
        assert!(requires_protection(&Method::POST, "/api/v1/auth/login/"));
    }

    #[test]
    fn token_is_taken_from_header_then_query() {
        let uri: Uri = "/x?a=1&_csrf=q%2Dtok&_csrf=second".parse().unwrap();
        assert!(is_valid(&headers(&[(CSRF_HEADER, "tok")]), &uri, "tok"));
        // ヘッダーがあればクエリは見ない
        assert!(!is_valid(&headers(&[(CSRF_HEADER, "wrong")]), &uri, "q-tok"));
        assert!(is_valid(&HeaderMap::new(), &uri, "q-tok"));
        assert!(!is_valid(&HeaderMap::new(), &"/x?a=1".parse().unwrap(), "tok"));
        assert!(!is_valid(&HeaderMap::new(), &"/x".parse().unwrap(), "tok"));
        assert!(!is_valid(&headers(&[(CSRF_HEADER, "")]), &uri, "tok"));
    }
}
