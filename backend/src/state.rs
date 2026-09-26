//! アプリケーション状態 (ハンドラー・ミドルウェアで共有する依存オブジェクト。Java 版の Spring Bean 相当)。

use std::sync::Arc;
use std::time::Duration;

use axum::extract::FromRef;
use sqlx::PgPool;

use crate::config::AppConfig;
use crate::repository::{OnlineBatchJobRepository, PgOnlineBatchJobRepository, PgUserStore, UserStore};
use crate::security::auth::AuthManager;
use crate::security::password::PasswordEncoder;
use crate::security::session::SessionStore;
use crate::service::{OnlineBatchService, OnlineBatchServiceImpl, UserService, UserServiceImpl};
use crate::util::json_body::DefaultLocale;
use crate::util::rate_limit::LoginRateLimiter;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub pool: PgPool,
    pub user_store: Arc<dyn UserStore>,
    pub password_encoder: Arc<PasswordEncoder>,
    pub auth: Arc<AuthManager>,
    pub sessions: Arc<SessionStore>,
    pub rate_limiter: Arc<LoginRateLimiter>,
    pub user_service: Arc<dyn UserService>,
    pub batch_service: Arc<dyn OnlineBatchService>,
}

impl AppState {
    /// PostgreSQL の実装で状態を組み立てる。
    pub fn new(config: AppConfig, pool: PgPool) -> Self {
        let user_store: Arc<dyn UserStore> = Arc::new(PgUserStore::new(pool.clone()));
        let batch_repository: Arc<dyn OnlineBatchJobRepository> =
            Arc::new(PgOnlineBatchJobRepository::new(pool.clone()));
        Self::with_repositories(config, pool, user_store, batch_repository)
    }

    /// Repository を差し替えて状態を組み立てる (テスト用)。
    pub fn with_repositories(
        config: AppConfig,
        pool: PgPool,
        user_store: Arc<dyn UserStore>,
        batch_repository: Arc<dyn OnlineBatchJobRepository>,
    ) -> Self {
        let password_encoder = Arc::new(PasswordEncoder::new(config.pepper.clone()));
        let auth = Arc::new(AuthManager::new(Arc::clone(&user_store), Arc::clone(&password_encoder)));
        let sessions = Arc::new(SessionStore::new(Duration::from_secs(config.session.timeout_secs)));
        let user_service: Arc<dyn UserService> = Arc::new(UserServiceImpl::new(
            Arc::clone(&user_store),
            Arc::clone(&password_encoder),
        ));
        Self {
            config: Arc::new(config),
            pool,
            user_store,
            password_encoder,
            auth,
            sessions,
            rate_limiter: Arc::new(LoginRateLimiter::new()),
            user_service,
            batch_service: Arc::new(OnlineBatchServiceImpl::new(batch_repository)),
        }
    }
}

impl FromRef<AppState> for DefaultLocale {
    fn from_ref(state: &AppState) -> Self {
        Self(state.config.default_locale)
    }
}
