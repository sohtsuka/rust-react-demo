//! JSON リクエスト本文の抽出器 (Spring MVC の `@RequestBody` / `@Valid @RequestBody` 相当)。

use axum::body::Bytes;
use axum::extract::{FromRef, FromRequest, Request};
use axum::http::{HeaderMap, header};

use crate::exception::AppError;
use crate::model::dto::error_response::ErrorDetail;
use crate::state::AppState;
use crate::util::jackson::{FromJson, JsonObject};
use crate::util::locale::Locale;
use crate::util::validation::{Validate, ValidatedBody, Violations};

/// Accept-Language が無い / 日英以外のときに使う言語。アプリ状態から取り出す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultLocale(pub Locale);

impl FromRef<AppState> for DefaultLocale {
    fn from_ref(state: &AppState) -> Self {
        Self(state.config.default_locale)
    }
}

/// `@RequestBody`。JSON として読めなければ 400 (`HttpMessageNotReadableException` 相当)。
#[derive(Debug)]
pub struct JsonBody<T>(pub T);

impl<T, S> FromRequest<S> for JsonBody<T>
where
    T: FromJson,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        if !is_json_content_type(request.headers()) {
            // Content-Type が JSON でない場合、Java 版は HttpMediaTypeNotSupportedException を
            // GlobalExceptionHandler の Exception ハンドラーが拾って 500 になる (実機で確認済み)
            return Err(AppError::internal("Content-Type が application/json ではありません"));
        }
        let body = Bytes::from_request(request, state)
            .await
            .map_err(|_| AppError::MessageNotReadable)?;
        let object = JsonObject::parse(&body).map_err(|_| AppError::MessageNotReadable)?;
        T::from_json(&object)
            .map(Self)
            .map_err(|_| AppError::MessageNotReadable)
    }
}

/// Jackson のコンバーターが扱う Content-Type (`application/json` と `application/*+json`)。
fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let mime = value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    mime.strip_prefix("application/")
        .is_some_and(|subtype| subtype == "json" || subtype.ends_with("+json"))
}

/// `@Valid @RequestBody`。バリデーションエラーは Accept-Language の言語で 400 を返す。
#[derive(Debug)]
pub struct ValidatedJson<T>(pub T);

impl<T, S> FromRequest<S> for ValidatedJson<T>
where
    T: ValidatedBody,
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
        let JsonBody(raw) = JsonBody::<T::Raw>::from_request(request, state).await?;

        let mut violations = Violations::default();
        raw.validate(&mut violations);
        if violations.is_empty() {
            return Ok(Self(T::from_valid(raw)));
        }
        let locale = Locale::from_accept_language(accept_language.as_deref(), DefaultLocale::from_ref(state).0);
        let details = violations
            .into_details(locale)
            .into_iter()
            .map(|e| ErrorDetail {
                field: e.field,
                message: e.message,
            })
            .collect();
        Err(AppError::Validation(details))
    }
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use axum::response::Response;
    use axum::routing::post;
    use tower::ServiceExt;

    use super::*;
    use crate::util::jackson::NotReadable;

    #[derive(Debug)]
    struct SampleRaw {
        user_name: Option<String>,
        count: Option<i32>,
    }

    impl FromJson for SampleRaw {
        fn from_json(object: &JsonObject) -> Result<Self, NotReadable> {
            Ok(Self {
                user_name: object.string("userName")?,
                count: object.integer("count")?,
            })
        }
    }

    impl Validate for SampleRaw {
        fn validate(&self, v: &mut Violations) {
            v.not_blank("userName", self.user_name.as_deref(), None);
            v.min("count", self.count.map(i64::from), 1, None);
        }
    }

    struct Sample {
        user_name: String,
    }

    impl ValidatedBody for Sample {
        type Raw = SampleRaw;

        fn from_valid(raw: SampleRaw) -> Self {
            Self {
                user_name: raw.user_name.unwrap_or_default(),
            }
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
                post(|JsonBody(s): JsonBody<SampleRaw>| async move { format!("{:?}", s.count) }),
            )
            .route(
                "/valid",
                post(|ValidatedJson(s): ValidatedJson<Sample>| async move { s.user_name }),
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

    async fn text(response: Response) -> String {
        String::from_utf8(to_bytes(response.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
    }

    async fn json(response: Response) -> serde_json::Value {
        serde_json::from_str(&text(response).await).unwrap()
    }

    #[tokio::test]
    async fn json_body_accepts_json_content_types() {
        for content_type in [
            "application/json",
            "application/json;charset=UTF-8",
            "APPLICATION/JSON",
            "application/problem+json",
        ] {
            let response = send(app(Locale::Ja), "/plain", Some(content_type), None, r#"{"count":"3"}"#).await;
            assert_eq!(response.status(), StatusCode::OK, "{content_type}");
            assert_eq!(text(response).await, "Some(3)");
        }
    }

    #[tokio::test]
    async fn unreadable_body_is_400() {
        for body in [
            "",
            "{",
            r#"{"count":"x"}"#,
            r#"{"count":3000000000}"#,
            "[]",
            r#"{"userName":[]}"#,
        ] {
            let response = send(app(Locale::Ja), "/plain", Some("application/json"), None, body).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
            let json = json(response).await;
            assert_eq!(json["code"], "VALIDATION_ERROR");
            assert_eq!(json["message"], "リクエストボディの形式が正しくありません");
        }
    }

    #[tokio::test]
    async fn non_json_content_type_is_500() {
        for content_type in [None, Some("text/plain"), Some("application/xml"), Some("json")] {
            let response = send(app(Locale::Ja), "/plain", content_type, None, "{}").await;
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR, "{content_type:?}");
        }
        let request = Request::post("/plain")
            .header(header::CONTENT_TYPE, header::HeaderValue::from_bytes(b"\xff").unwrap())
            .body(Body::from("{}"))
            .unwrap();
        let response = app(Locale::Ja).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn body_read_error_is_400() {
        let request = Request::post("/plain")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(vec![b' '; 3 * 1024 * 1024]))
            .unwrap();
        let response = app(Locale::Ja).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn validated_json_passes_valid_body() {
        let body = r#"{"userName":"admin","count":1}"#;
        let response = send(app(Locale::Ja), "/valid", Some("application/json"), None, body).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(text(response).await, "admin");
    }

    #[tokio::test]
    async fn validated_json_rejects_unreadable_body_before_validation() {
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
