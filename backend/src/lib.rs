//! Rust 版バックエンド (spring-react-demo/backend の移植)。

use axum::Router;
use tokio::net::TcpListener;

/// アプリケーションのルーターを組み立てる。
pub fn build_app() -> Router {
    Router::new()
}

/// 指定のリスナーで HTTP サーバーを起動し、`shutdown` が完了したら停止する。
pub async fn serve(listener: TcpListener, shutdown: impl Future<Output = ()> + Send + 'static) -> std::io::Result<()> {
    axum::serve(listener, build_app())
        .with_graceful_shutdown(shutdown)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn build_app_returns_not_found_for_unknown_route() {
        let response = build_app()
            .oneshot(Request::get("/api/v1/unknown").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn serve_stops_when_shutdown_completes() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        serve(listener, async {}).await.unwrap();
    }
}
