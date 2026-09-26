//! run (DB 接続 → マイグレーション → サーバー起動) の結合テスト。

#![allow(clippy::unwrap_used, clippy::expect_used)] // テストコード

mod common;

use app::config::AppConfig;
use tokio_util::sync::CancellationToken;

fn cancelled() -> CancellationToken {
    let token = CancellationToken::new();
    token.cancel();
    token
}

fn config(db: &app::config::DbConfig, port: u16) -> AppConfig {
    let mut config = AppConfig::load(|name| (name == "APP_PROFILE").then(|| "dev".to_owned()), None).unwrap();
    config.db = db.clone();
    config.server_port = port;
    config
}

#[tokio::test]
async fn run_migrates_and_serves_until_shutdown() {
    let test_db = common::start_postgres().await;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let shutdown = CancellationToken::new();
    let server = tokio::spawn(app::run(config(&test_db.config, port), shutdown.clone()));

    // 起動を待ってから HTTP で疎通を確認する
    let mut connected = false;
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            connected = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(connected);
    shutdown.cancel();
    server.await.unwrap().unwrap();

    // dev プロファイルなので testdata も適用されている
    let pool = app::db::connect(&test_db.config).await.unwrap();
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(users, 3);
}

#[tokio::test]
async fn run_fails_when_database_connection_fails() {
    let test_db = common::start_postgres().await;
    let mut db = test_db.config.clone();
    db.password = "wrong".into();
    assert!(app::run(config(&db, 0), cancelled()).await.is_err());
}

#[tokio::test]
async fn run_fails_when_migration_fails() {
    let test_db = common::start_postgres().await;
    let pool = app::db::connect(&test_db.config).await.unwrap();
    app::db::migrate(&pool, false).await.unwrap();
    sqlx::query("UPDATE _sqlx_migrations SET checksum = '\\x00' WHERE version = 1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(app::run(config(&test_db.config, 0), cancelled()).await.is_err());
}

#[tokio::test]
async fn run_fails_when_port_is_in_use() {
    let test_db = common::start_postgres().await;
    let occupied = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    assert!(app::run(config(&test_db.config, port), cancelled()).await.is_err());
}
