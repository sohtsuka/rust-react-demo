//! ログイン API のレート制限のミドルウェア (Java 版 `RateLimitInterceptor`)。ログインのルートにだけ付ける。

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;

use crate::exception::{ErrorCode, json_error_with_charset};
use crate::model::dto::error_response::ErrorResponse;
use crate::security::rate_limit::client_ip;
use crate::state::AppState;
use crate::web::client_addr::remote_addr;

/// 超過したら 429 (Content-Type は charset 付き)。
pub async fn rate_limit(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let (request, remote) = remote_addr(request).await;
    let ip = client_ip(request.headers(), remote, state.config.trusted_proxy_count);
    if state.rate_limiter.try_acquire(&ip) {
        return next.run(request).await;
    }
    json_error_with_charset(
        StatusCode::TOO_MANY_REQUESTS,
        &ErrorResponse::of(
            ErrorCode::RateLimitExceeded.code(),
            ErrorCode::RateLimitExceeded.message(),
        ),
    )
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;

    #[tokio::test]
    async fn middleware_returns_429_after_limit() {
        use axum::Router;
        use axum::body::{Body, to_bytes};
        use axum::extract::connect_info::MockConnectInfo;
        use axum::http::{Request, header};
        use axum::routing::post;
        use tower::ServiceExt;

        let state = crate::test_support::lazy_state();
        let app = Router::new()
            .route("/api/v1/auth/login", post(|| async { "ok" }))
            .route_layer(axum::middleware::from_fn_with_state(state.clone(), rate_limit))
            .with_state(state)
            .layer(MockConnectInfo(SocketAddr::from(([10, 0, 0, 9], 1234))));
        let send = |app: Router| async move {
            app.oneshot(Request::post("/api/v1/auth/login").body(Body::empty()).unwrap())
                .await
                .unwrap()
        };
        for _ in 0..60 {
            assert_eq!(send(app.clone()).await.status(), StatusCode::OK);
        }
        let limited = send(app).await;
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            limited.headers()[header::CONTENT_TYPE],
            "application/json;charset=UTF-8"
        );
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(limited.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(body["code"], "RATE_LIMIT_EXCEEDED");
        assert_eq!(
            body["message"],
            "リクエストが多すぎます。しばらく待ってから再試行してください"
        );
    }
}
