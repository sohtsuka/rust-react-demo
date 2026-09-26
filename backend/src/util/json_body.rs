//! JSON リクエストボディの抽出器 (Spring MVC の `@RequestBody` / `@Valid @RequestBody` 相当)。

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRef, FromRequest, Request};
use axum::http::header;
use serde::de::DeserializeOwned;

use crate::exception::AppError;
use crate::util::locale::Locale;
use crate::util::validation::{Validate, Violations};

/// Accept-Language が無い / 日英以外のときに使う言語。アプリ状態から取り出す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultLocale(pub Locale);

/// `@RequestBody`。JSON として読めなければ 400 (`HttpMessageNotReadableException` 相当)。
#[derive(Debug)]
pub struct JsonBody<T>(pub T);

impl<T, S> FromRequest<S> for JsonBody<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            // Content-Type が JSON でない場合、Java 版は HttpMediaTypeNotSupportedException を
            // GlobalExceptionHandler の Exception ハンドラーが拾って 500 になる (Phase 6 の差分テストで確認する)
            Err(JsonRejection::MissingJsonContentType(rejection)) => Err(AppError::internal(rejection)),
            Err(_) => Err(AppError::MessageNotReadable),
        }
    }
}

/// `@Valid @RequestBody`。バリデーションエラーは Accept-Language の言語で 400 を返す。
#[derive(Debug)]
pub struct ValidatedJson<T>(pub T);

impl<T, S> FromRequest<S> for ValidatedJson<T>
where
    T: DeserializeOwned + Validate,
    S: Send + Sync,
    DefaultLocale: FromRef<S>,
{
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let accept_language = request
            .headers()
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let JsonBody(value) = JsonBody::<T>::from_request(request, state).await?;

        let mut violations = Violations::default();
        value.validate(&mut violations);
        if violations.is_empty() {
            return Ok(Self(value));
        }
        let locale = Locale::from_accept_language(accept_language.as_deref(), DefaultLocale::from_ref(state).0);
        Err(AppError::Validation(violations.into_details(locale)))
    }
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use axum::response::Response;
    use axum::routing::post;
    use serde::Deserialize;
    use tower::ServiceExt;

    use super::*;

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Sample {
        user_name: Option<String>,
        count: Option<i32>,
    }

    impl Validate for Sample {
        fn validate(&self, v: &mut Violations) {
            v.not_blank("userName", self.user_name.as_deref(), None);
            v.min("count", self.count.map(i64::from), 1, None);
        }
    }

    impl FromRef<Locale> for DefaultLocale {
        fn from_ref(locale: &Locale) -> Self {
            Self(*locale)
        }
    }

    fn app(default_locale: Locale) -> Router {
        Router::new()
            .route(
                "/plain",
                post(|JsonBody(s): JsonBody<Sample>| async move { format!("{:?}", s.count) }),
            )
            .route(
                "/valid",
                post(|ValidatedJson(s): ValidatedJson<Sample>| async move { s.user_name.unwrap_or_default() }),
            )
            .with_state(default_locale)
    }

    async fn send(app: Router, uri: &str, content_type: Option<&str>, lang: Option<&str>, body: &str) -> Response {
        let mut request = Request::post(uri);
        if let Some(content_type) = content_type {
            request = request.header(header::CONTENT_TYPE, content_type);
        }
        if let Some(lang) = lang {
            request = request.header(header::ACCEPT_LANGUAGE, lang);
        }
        app.oneshot(request.body(Body::from(body.to_owned())).unwrap())
            .await
            .unwrap()
    }

    async fn json(response: Response) -> serde_json::Value {
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn json_body_parses_valid_json() {
        let response = send(
            app(Locale::Ja),
            "/plain",
            Some("application/json"),
            None,
            r#"{"count":3}"#,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&bytes[..], b"Some(3)");
    }

    #[tokio::test]
    async fn unreadable_body_is_400() {
        for body in ["", "{", r#"{"count":"x"}"#, r#"{"count":3000000000}"#, "[]"] {
            let response = send(app(Locale::Ja), "/plain", Some("application/json"), None, body).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
            let json = json(response).await;
            assert_eq!(json["code"], "VALIDATION_ERROR");
            assert_eq!(json["message"], "リクエストボディの形式が正しくありません");
        }
    }

    #[tokio::test]
    async fn non_json_content_type_is_500() {
        for content_type in [None, Some("text/plain")] {
            let response = send(app(Locale::Ja), "/plain", content_type, None, "{}").await;
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        }
    }

    #[tokio::test]
    async fn validated_json_passes_valid_body() {
        let response = send(
            app(Locale::Ja),
            "/valid",
            Some("application/json"),
            None,
            r#"{"userName":"admin","count":1}"#,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn validated_json_rejects_invalid_body_before_validation() {
        let response = send(app(Locale::Ja), "/valid", Some("application/json"), None, "{").await;
        assert_eq!(
            json(response).await["message"],
            "リクエストボディの形式が正しくありません"
        );
    }

    #[tokio::test]
    async fn validation_messages_follow_accept_language() {
        let body = r#"{"userName":" ","count":0}"#;
        let cases = [
            (Locale::Ja, None, "空白は許可されていません", "1 以上の値にしてください"),
            (
                Locale::En,
                None,
                "must not be blank",
                "must be greater than or equal to 1",
            ),
            (
                Locale::Ja,
                Some("en-US,en;q=0.9"),
                "must not be blank",
                "must be greater than or equal to 1",
            ),
            (
                Locale::En,
                Some("ja"),
                "空白は許可されていません",
                "1 以上の値にしてください",
            ),
            (
                Locale::Ja,
                Some("de"),
                "空白は許可されていません",
                "1 以上の値にしてください",
            ),
        ];
        for (default_locale, lang, blank, min) in cases {
            let response = send(app(default_locale), "/valid", Some("application/json"), lang, body).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let json = json(response).await;
            assert_eq!(json["message"], "入力内容に誤りがあります");
            assert_eq!(
                json["details"],
                serde_json::json!([
                    {"field": "userName", "message": blank},
                    {"field": "count", "message": min},
                ])
            );
        }
    }

    #[tokio::test]
    async fn non_ascii_accept_language_uses_default() {
        let request = Request::post("/valid")
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::ACCEPT_LANGUAGE,
                header::HeaderValue::from_bytes(b"\xe6\x97\xa5").unwrap(),
            )
            .body(Body::from("{}"))
            .unwrap();
        let response = app(Locale::En).oneshot(request).await.unwrap();
        assert_eq!(json(response).await["details"][0]["message"], "must not be blank");
    }
}
