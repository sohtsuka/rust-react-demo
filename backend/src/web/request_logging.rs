//! リクエスト・レスポンスのログ (Java 版 `RequestLoggingInterceptor` 相当、DEBUG レベル)。

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use tokio::time::Instant;

use crate::web::client_addr::remote_addr;

pub async fn log_requests(request: Request, next: Next) -> Response {
    let (request, remote) = remote_addr(request).await;
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let remote = remote.map(|addr| addr.ip().to_string()).unwrap_or_default();
    // ログの引数は出力されるときだけ評価されるため、メッセージは先に組み立てる
    let message = format!("Request: [{method} {path}] from {remote}");
    tracing::debug!(message);

    let started = Instant::now();
    let response = next.run(request).await;
    let message = format!(
        "Response: [{method} {path}] status={} duration={}ms",
        response.status().as_u16(),
        started.elapsed().as_millis()
    );
    tracing::debug!(message);
    response
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use axum::middleware;
    use axum::routing::get;
    use std::net::SocketAddr;
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn passes_response_through() {
        let _guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::DEBUG)
                .with_test_writer()
                .finish(),
        );
        let app = Router::new()
            .route("/ok", get(|| async { "ok" }))
            .layer(middleware::from_fn(log_requests))
            .layer(axum::extract::connect_info::MockConnectInfo(SocketAddr::from((
                [127, 0, 0, 1],
                1234,
            ))));
        let response = app
            .oneshot(axum::http::Request::get("/ok").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }
}
