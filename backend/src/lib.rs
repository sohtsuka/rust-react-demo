//! Rust 版バックエンド (spring-react-demo/backend の移植)。

pub mod config;
pub mod controller;
pub mod db;
pub mod exception;
pub mod logging;
pub mod model;
pub mod repository;
pub mod security;
pub mod service;
pub mod state;
pub mod util;
pub mod web;

#[cfg(test)]
#[allow(dead_code)] // 後続のフェーズのテストでも使う補助関数を含む
pub(crate) mod test_support;

use std::net::SocketAddr;

use axum::Router;
use axum::middleware;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::config::AppConfig;
use crate::state::AppState;

/// アプリケーションのルーターを組み立てる。
pub fn build_app(state: AppState) -> Router {
    with_layers(controller::routes(&state), state)
}

/// ルートに共通のミドルウェアを付ける。外側から順に:
/// リクエストログ → セキュリティ (セッション・CSRF・認証・URL 認可・ヘッダー) → 500 エラーのログ → ハンドラー
pub(crate) fn with_layers(routes: Router<AppState>, state: AppState) -> Router {
    routes
        .layer(middleware::from_fn(exception::log_internal_errors))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            web::security_filter::security_filter,
        ))
        .layer(middleware::from_fn(web::request_logging::log_requests))
        .with_state(state)
}

/// 指定のリスナーで HTTP サーバーを起動し、`shutdown` がキャンセルされたら停止する。
pub async fn serve(listener: TcpListener, state: AppState, shutdown: CancellationToken) -> std::io::Result<()> {
    // レート制限・ログで接続元アドレスを使うため ConnectInfo を付ける
    axum::serve(
        listener,
        build_app(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown.cancelled_owned())
    .await
}

/// DB 接続・マイグレーションを行ってからサーバーを起動する。
pub async fn run(config: AppConfig, shutdown: CancellationToken) -> anyhow::Result<()> {
    let pool = db::connect(&config.db).await?;
    db::migrate(&pool, config.apply_testdata).await?;
    let listener = TcpListener::bind(("0.0.0.0", config.server_port)).await?;
    let message = format!("Started on port {} (profile: {:?})", config.server_port, config.profile);
    tracing::info!(message);
    let state = AppState::new(config, pool);
    state.sessions.spawn_purge_task(shutdown.clone());
    let batch_service = std::sync::Arc::clone(&state.batch_service);
    let served = serve(listener, state, shutdown).await;
    // 実行中のバッチを中断し、「ジョブが中断されました」の記録が終わるまで待ってから終了する
    batch_service.shutdown().await;
    served.map_err(anyhow::Error::from)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::*;
    use crate::test_support;
    use crate::util::locale::Locale;
    use crate::web::json_body::DefaultLocale;

    #[tokio::test]
    async fn build_app_requires_authentication() {
        let response = build_app(test_support::lazy_state())
            .oneshot(Request::get("/api/v1/unknown").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn serve_stops_when_shutdown_completes() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let shutdown = CancellationToken::new();
        shutdown.cancel();
        serve(listener, test_support::lazy_state(), shutdown).await.unwrap();
    }

    #[tokio::test]
    async fn default_locale_comes_from_config() {
        assert_eq!(
            DefaultLocale::from_ref(&test_support::lazy_state()),
            DefaultLocale(Locale::Ja)
        );
    }
}
