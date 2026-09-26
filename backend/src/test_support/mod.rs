//! 単体テスト用の補助 (Java 版のテストコード相当のため、カバレッジ計測の対象外)。

pub mod api;
pub mod fake_batch_repository;
pub mod fake_user_store;
pub mod fixtures;

use std::sync::Arc;

use sqlx::postgres::PgPoolOptions;

use crate::config::AppConfig;
use crate::db;
use crate::repository::UserStore;
use crate::state::AppState;

/// test プロファイルの設定 (既定の言語は日本語)。
pub fn test_config() -> AppConfig {
    AppConfig::load(
        |name| (name == "APP_PROFILE").then(|| "test".to_owned()),
        Some("ja_JP.UTF-8"),
    )
    .unwrap()
}

/// DB に接続しない (最初の利用時に接続する) プール。
pub fn lazy_pool(config: &AppConfig) -> sqlx::PgPool {
    PgPoolOptions::new().connect_lazy_with(db::connect_options(&config.db).unwrap())
}

/// DB に接続しない状態。ルーティングだけを確かめるテスト用。
pub fn lazy_state() -> AppState {
    let config = test_config();
    let pool = lazy_pool(&config);
    AppState::new(config, pool)
}

/// UserStore を差し替えた状態。
pub fn state_with_store(store: Arc<dyn UserStore>) -> AppState {
    let config = test_config();
    let pool = lazy_pool(&config);
    AppState::with_repositories(
        config,
        pool,
        store,
        Arc::new(fake_batch_repository::FakeBatchRepository::default()),
    )
}
