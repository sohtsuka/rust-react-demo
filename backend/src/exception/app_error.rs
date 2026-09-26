use axum::Json;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::exception::ErrorCode;
use crate::model::dto::error_response::{ErrorDetail, ErrorResponse};

/// アプリケーションのエラー。Java 版で `GlobalExceptionHandler` が扱っていた例外に対応する。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AppError {
    /// 業務エラー (`AppException`)
    #[error("{message}")]
    App { code: ErrorCode, message: String },
    /// リクエストボディのバリデーションエラー (`MethodArgumentNotValidException`)
    #[error("validation failed")]
    Validation(Vec<ErrorDetail>),
    /// 未認証 (`AuthenticationException`)
    #[error("unauthorized")]
    Unauthorized,
    /// メソッドレベルの権限不足 (`AccessDeniedException`)
    #[error("forbidden")]
    Forbidden,
    /// JSON として読めないリクエストボディ (`HttpMessageNotReadableException`)
    #[error("message not readable")]
    MessageNotReadable,
    /// 未対応の HTTP メソッド (`HttpRequestMethodNotSupportedException`)
    #[error("method not allowed")]
    MethodNotAllowed,
    /// その他の想定外のエラー。内容はログにのみ出力し、レスポンスには含めない
    #[error("{0}")]
    Internal(String),
}

impl AppError {
    /// エラーコードの既定メッセージで業務エラーを作る (`new AppException(code)`)。
    pub fn new(code: ErrorCode) -> Self {
        Self::with_message(code, code.message())
    }

    /// メッセージを指定して業務エラーを作る (`new AppException(code, message)`)。
    pub fn with_message(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::App {
            code,
            message: message.into(),
        }
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        Self::Internal(error.to_string())
    }

    fn status_and_body(&self) -> (StatusCode, ErrorResponse) {
        let simple = |code: ErrorCode| (code.status(), ErrorResponse::of(code.code(), code.message()));
        match self {
            Self::App { code, message } => (code.status(), ErrorResponse::of(code.code(), message.clone())),
            Self::Validation(details) => (
                StatusCode::BAD_REQUEST,
                ErrorResponse::with_details(
                    ErrorCode::ValidationError.code(),
                    ErrorCode::ValidationError.message(),
                    details.clone(),
                ),
            ),
            Self::Unauthorized => simple(ErrorCode::Unauthorized),
            Self::Forbidden => simple(ErrorCode::Forbidden),
            Self::MessageNotReadable => (
                StatusCode::BAD_REQUEST,
                ErrorResponse::of(
                    ErrorCode::ValidationError.code(),
                    "リクエストボディの形式が正しくありません",
                ),
            ),
            Self::MethodNotAllowed => (
                StatusCode::METHOD_NOT_ALLOWED,
                ErrorResponse::of(
                    "METHOD_NOT_ALLOWED",
                    "このエンドポイントではサポートされていないHTTPメソッドです",
                ),
            ),
            Self::Internal(_) => simple(ErrorCode::InternalServerError),
        }
    }
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        Self::internal(error)
    }
}

/// 500 エラーの詳細。[`log_internal_errors`] がリクエスト情報と合わせてログに出す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternalErrorLog(pub String);

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, body) = self.status_and_body();
        // ハンドラーからの応答は Spring MVC と同じく charset なしの application/json
        let mut response = (status, Json(body)).into_response();
        if let Self::Internal(detail) = self {
            response.extensions_mut().insert(InternalErrorLog(detail));
        }
        response
    }
}

/// セキュリティ層 (401 / URL レベルの 403 / CSRF の 403) と 429 のレスポンス。
/// Java 版はこれらをサーブレットの `response.getWriter()` で書いており、
/// Content-Type が `application/json;charset=UTF-8` になる。
pub fn json_error_with_charset(status: StatusCode, body: &ErrorResponse) -> Response {
    let mut response = (status, Json(body)).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json;charset=UTF-8"),
    );
    response
}

/// 500 エラーをリクエストのメソッド・URI と合わせてログに出すミドルウェア
/// (Java 版 `GlobalExceptionHandler#handleGeneral` のログ出力に相当)。
pub async fn log_internal_errors(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let response = next.run(request).await;
    if let Some(InternalErrorLog(detail)) = response.extensions().get::<InternalErrorLog>() {
        // ログの引数は出力されるときだけ評価されるため、メッセージは先に組み立てる
        let message = format!("Unhandled exception for request [{method}] {}: {detail}", uri.path());
        tracing::error!("{message}");
    }
    response
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::middleware;
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;

    async fn body_json(response: Response) -> serde_json::Value {
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn check(error: AppError, status: u16, code: &str, message: &str) -> serde_json::Value {
        let response = error.into_response();
        assert_eq!(response.status().as_u16(), status);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        let json = body_json(response).await;
        assert_eq!(json["code"], code);
        assert_eq!(json["message"], message);
        assert!(json["timestamp"].as_str().unwrap().ends_with('Z'));
        json
    }

    #[tokio::test]
    async fn app_error_uses_code_status_and_message() {
        check(
            AppError::new(ErrorCode::UserNotFound),
            404,
            "USER_NOT_FOUND",
            "ユーザーが見つかりません",
        )
        .await;
        let json = check(
            AppError::with_message(
                ErrorCode::ValidationError,
                "失敗させる件番は処理件数以下で指定してください",
            ),
            400,
            "VALIDATION_ERROR",
            "失敗させる件番は処理件数以下で指定してください",
        )
        .await;
        assert_eq!(json["details"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn validation_error_includes_details() {
        let details = vec![ErrorDetail {
            field: "username".into(),
            message: "空白は許可されていません".into(),
        }];
        let json = check(
            AppError::Validation(details),
            400,
            "VALIDATION_ERROR",
            "入力内容に誤りがあります",
        )
        .await;
        assert_eq!(
            json["details"],
            serde_json::json!([{"field": "username", "message": "空白は許可されていません"}])
        );
    }

    #[tokio::test]
    async fn framework_errors_match_global_exception_handler() {
        check(AppError::Unauthorized, 401, "UNAUTHORIZED", "認証が必要です").await;
        check(AppError::Forbidden, 403, "FORBIDDEN", "この操作を行う権限がありません").await;
        check(
            AppError::MessageNotReadable,
            400,
            "VALIDATION_ERROR",
            "リクエストボディの形式が正しくありません",
        )
        .await;
        check(
            AppError::MethodNotAllowed,
            405,
            "METHOD_NOT_ALLOWED",
            "このエンドポイントではサポートされていないHTTPメソッドです",
        )
        .await;
    }

    #[tokio::test]
    async fn internal_error_hides_detail_and_keeps_it_for_logging() {
        let response = AppError::from(sqlx::Error::PoolTimedOut).into_response();
        assert_eq!(
            response.extensions().get::<InternalErrorLog>().map(|l| l.0.clone()),
            Some(sqlx::Error::PoolTimedOut.to_string())
        );
        let json = body_json(response).await;
        assert_eq!(json["code"], "INTERNAL_SERVER_ERROR");
        assert_eq!(json["message"], "サーバー内部エラーが発生しました");
    }

    #[test]
    fn display_shows_message_or_detail() {
        assert_eq!(
            AppError::new(ErrorCode::Forbidden).to_string(),
            "この操作を行う権限がありません"
        );
        assert_eq!(AppError::internal("boom").to_string(), "boom");
    }

    #[tokio::test]
    async fn json_error_with_charset_sets_utf8_content_type() {
        let response = json_error_with_charset(
            StatusCode::UNAUTHORIZED,
            &ErrorResponse::of("UNAUTHORIZED", "認証が必要です"),
        );
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/json;charset=UTF-8"
        );
        assert_eq!(body_json(response).await["code"], "UNAUTHORIZED");
    }

    #[tokio::test]
    async fn log_internal_errors_passes_responses_through() {
        // ログの引数も評価されるよう、このテストの間だけログ出力を有効にする
        let _guard = tracing::subscriber::set_default(tracing_subscriber::fmt().with_test_writer().finish());
        let app = Router::new()
            .route("/ok", get(|| async { "ok" }))
            .route("/boom", get(|| async { AppError::internal("boom") }))
            .layer(middleware::from_fn(log_internal_errors));
        let ok = app
            .clone()
            .oneshot(axum::http::Request::get("/ok").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let boom = app
            .oneshot(axum::http::Request::get("/boom").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(boom.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
