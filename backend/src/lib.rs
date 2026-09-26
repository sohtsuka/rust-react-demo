//! Rust 版バックエンド (spring-react-demo/backend の移植)。

pub mod config;
pub mod db;
pub mod exception;
pub mod logging;
pub mod model;
pub mod repository;
pub mod state;
pub mod util;

use std::sync::Arc;

use axum::Router;
use axum::middleware;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::config::AppConfig;
use crate::state::AppState;

/// アプリケーションのルーターを組み立てる。
pub fn build_app(state: AppState) -> Router {
    Router::new()
        .layer(middleware::from_fn(exception::log_internal_errors))
        .with_state(state)
}

/// 指定のリスナーで HTTP サーバーを起動し、`shutdown` がキャンセルされたら停止する。
pub async fn serve(listener: TcpListener, state: AppState, shutdown: CancellationToken) -> std::io::Result<()> {
    axum::serve(listener, build_app(state))
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await
}

/// DB 接続・マイグレーションを行ってからサーバーを起動する。
pub async fn run(config: AppConfig, shutdown: CancellationToken) -> anyhow::Result<()> {
    let pool = db::connect(&config.db).await?;
    db::migrate(&pool, config.apply_testdata).await?;
    let listener = TcpListener::bind(("0.0.0.0", config.server_port)).await?;
    tracing::info!("Started on port {} (profile: {:?})", config.server_port, config.profile);
    let state = AppState {
        config: Arc::new(config),
        pool,
    };
    serve(listener, state, shutdown).await.map_err(anyhow::Error::from)
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::Arc;

    use sqlx::postgres::PgPoolOptions;

    use crate::config::AppConfig;
    use crate::db;
    use crate::state::AppState;

    /// DB に接続しない (最初の利用時に接続する) 状態。ルーティングだけを確かめるテスト用。
    pub fn lazy_state() -> AppState {
        let config = AppConfig::load(
            |name| (name == "APP_PROFILE").then(|| "test".to_owned()),
            Some("ja_JP.UTF-8"),
        )
        .unwrap();
        let pool = PgPoolOptions::new().connect_lazy_with(db::connect_options(&config.db).unwrap());
        AppState {
            config: Arc::new(config),
            pool,
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::*;
    use crate::util::json_body::DefaultLocale;
    use crate::util::locale::Locale;

    #[tokio::test]
    async fn build_app_returns_not_found_for_unknown_route() {
        let response = build_app(test_support::lazy_state())
            .oneshot(Request::get("/api/v1/unknown").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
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
