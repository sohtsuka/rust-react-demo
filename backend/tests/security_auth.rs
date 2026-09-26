//! 認証 (AuthManager) を PostgreSQL と Java 版が作った開発用データで確かめる結合テスト。

#![allow(clippy::unwrap_used, clippy::expect_used)] // テストコード

mod common;

use app::config::AppConfig;
use app::security::auth::AuthError;
use app::state::AppState;

#[tokio::test]
async fn dev_users_can_log_in_with_java_generated_hashes() {
    let (_db, pool) = common::migrated_pool().await;
    app::db::migrate(&pool, true).await.unwrap();
    let config = AppConfig::load(|name| (name == "APP_PROFILE").then(|| "dev".to_owned()), None).unwrap();
    let state = AppState::new(config, pool);

    for username in ["admin", "manager", "user1"] {
        let user = state.auth.authenticate(username, "Password1!").await.unwrap();
        assert_eq!(user.username, username);
    }
    assert!(matches!(
        state.auth.authenticate("admin", "wrong").await,
        Err(AuthError::BadCredentials)
    ));
    assert!(matches!(
        state.auth.authenticate("nobody", "Password1!").await,
        Err(AuthError::BadCredentials)
    ));
}
