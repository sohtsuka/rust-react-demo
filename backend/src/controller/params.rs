//! パス・クエリパラメーターの変換 (Spring MVC の `@PathVariable Long` / `@RequestParam int` 相当)。
//! 変換できない値は Java 版と同じく 500 (MethodArgumentTypeMismatchException を
//! GlobalExceptionHandler の Exception ハンドラーが拾う) にする。

use axum::extract::{FromRequestParts, Path};
use axum::http::Uri;
use axum::http::request::Parts;

use crate::exception::AppError;
use crate::util::java_number::{spring_parse_int, spring_parse_long};

/// パスの `{id}` (long)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathId(pub i64);

impl<S: Send + Sync> FromRequestParts<S> for PathId {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Path(raw) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(AppError::internal)?;
        spring_parse_long(&raw)
            .map(Self)
            .ok_or_else(|| AppError::internal(format!("Failed to convert '{raw}' to Long")))
    }
}

/// クエリパラメーターの int。無い・空文字なら既定値、同名が複数あれば最初の値。
pub fn query_int(uri: &Uri, name: &str, default: i32) -> Result<i32, AppError> {
    let value = uri
        .query()
        .and_then(|query| form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == name))
        .map(|(_, value)| value.into_owned());
    match value.as_deref() {
        None | Some("") => Ok(default),
        Some(text) => {
            spring_parse_int(text).ok_or_else(|| AppError::internal(format!("Failed to convert '{text}' to int")))
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;

    #[test]
    fn query_int_rules() {
        let uri = |q: &str| -> Uri { format!("/x{q}").parse().unwrap() };
        assert_eq!(query_int(&uri(""), "page", 1), Ok(1));
        assert_eq!(query_int(&uri("?size=5"), "page", 1), Ok(1));
        assert_eq!(query_int(&uri("?page="), "page", 1), Ok(1));
        assert_eq!(query_int(&uri("?page=%202"), "page", 1), Ok(2));
        assert_eq!(query_int(&uri("?page=+1"), "page", 1), Ok(1));
        assert_eq!(query_int(&uri("?page=0x1"), "page", 1), Ok(1));
        assert_eq!(query_int(&uri("?page=1&page=5"), "page", 1), Ok(1));
        assert_eq!(query_int(&uri("?page=%D9%A1"), "page", 1), Ok(1));
        assert_eq!(
            query_int(&uri("?page=1.0"), "page", 1),
            Err(AppError::internal("Failed to convert '1.0' to int"))
        );
    }

    async fn call(app: Router, uri: &str) -> (StatusCode, String) {
        let response = app
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    async fn echo(PathId(id): PathId) -> String {
        id.to_string()
    }

    #[tokio::test]
    async fn path_id_follows_spring_conversion() {
        let app = Router::new().route("/users/{id}", get(echo));
        for (path, expected) in [
            ("1", "1"),
            ("+1", "1"),
            ("0x1", "1"),
            ("%231", "1"),
            ("%201", "1"),
            ("01", "1"),
            ("-1", "-1"),
        ] {
            assert_eq!(
                call(app.clone(), &format!("/users/{path}")).await,
                (StatusCode::OK, expected.to_owned())
            );
        }
        for path in ["abc", "1.0", "9223372036854775808"] {
            assert_eq!(
                call(app.clone(), &format!("/users/{path}")).await.0,
                StatusCode::INTERNAL_SERVER_ERROR
            );
        }
    }

    #[tokio::test]
    async fn path_id_without_path_parameter_is_internal_error() {
        let app = Router::new().route("/users", get(echo));
        assert_eq!(call(app, "/users").await.0, StatusCode::INTERNAL_SERVER_ERROR);
    }
}
