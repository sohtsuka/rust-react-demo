//! アプリケーション状態 (ハンドラー・ミドルウェアで共有する依存オブジェクト)。

use std::sync::Arc;

use axum::extract::FromRef;
use sqlx::PgPool;

use crate::config::AppConfig;
use crate::util::json_body::DefaultLocale;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub pool: PgPool,
}

impl FromRef<AppState> for DefaultLocale {
    fn from_ref(state: &AppState) -> Self {
        Self(state.config.default_locale)
    }
}
