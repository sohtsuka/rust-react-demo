//! db モジュール (接続・マイグレーション) の結合テスト。

#![allow(clippy::unwrap_used, clippy::expect_used)] // テストコード

mod common;

use app::db;
use sqlx::Row;

#[tokio::test]
async fn connect_sets_time_zone_and_statement_timeout() {
    let test_db = common::start_postgres().await;
    let pool = db::connect(&test_db.config).await.unwrap();
    let row = sqlx::query("SELECT current_setting('TimeZone') AS tz, current_setting('statement_timeout') AS st")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("tz"), db::local_time_zone());
    assert_eq!(row.get::<String, _>("st"), "30s");
}

#[tokio::test]
async fn connect_fails_with_wrong_password() {
    // コンテナを保持する値 (test_db) を生かしておくこと。破棄するとコンテナが止まり接続拒否になる
    let test_db = common::start_postgres().await;
    let mut config = test_db.config.clone();
    config.password = "wrong".into();
    let started = std::time::Instant::now();
    assert!(db::connect(&config).await.is_err());
    // 認証エラーは再試行されない (接続拒否は acquire_timeout の 30 秒まで再試行される)
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[tokio::test]
async fn migrate_creates_schema_without_testdata() {
    let test_db = common::start_postgres().await;
    let pool = db::connect(&test_db.config).await.unwrap();
    db::migrate(&pool, false).await.unwrap();
    // 2 回目は何もしない
    db::migrate(&pool, false).await.unwrap();

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables WHERE table_schema = 'public' ORDER BY table_name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(tables, ["_sqlx_migrations", "online_batch_jobs", "users"]);
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(users, 0);
}

#[tokio::test]
async fn migrate_with_testdata_inserts_dev_users_and_is_rerunnable() {
    let test_db = common::start_postgres().await;
    let pool = db::connect(&test_db.config).await.unwrap();
    db::migrate(&pool, true).await.unwrap();
    // testdata 適用後に testdata なし / ありで再実行しても失敗しない (ignore_missing)
    db::migrate(&pool, false).await.unwrap();
    db::migrate(&pool, true).await.unwrap();

    let users: Vec<(String, String)> = sqlx::query_as("SELECT username, role FROM users ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(
        users,
        [
            ("admin".to_owned(), "ADMIN".to_owned()),
            ("manager".to_owned(), "MANAGER".to_owned()),
            ("user1".to_owned(), "USER".to_owned()),
        ]
    );
    let versions: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(versions, [1, 2, 3, 100]);
}

#[tokio::test]
async fn migrate_fails_when_checksum_changed() {
    let test_db = common::start_postgres().await;
    let pool = db::connect(&test_db.config).await.unwrap();
    db::migrate(&pool, true).await.unwrap();

    // testdata のチェックサムが変わった場合 (Flyway の repair 相当は行わない)
    sqlx::query("UPDATE _sqlx_migrations SET checksum = '\\x00' WHERE version = 100")
        .execute(&pool)
        .await
        .unwrap();
    db::migrate(&pool, false).await.unwrap();
    assert!(db::migrate(&pool, true).await.is_err());

    // 本体のマイグレーションのチェックサムが変わった場合
    sqlx::query("UPDATE _sqlx_migrations SET checksum = '\\x00' WHERE version = 1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(db::migrate(&pool, false).await.is_err());
}

#[tokio::test]
async fn current_timestamp_uses_local_time_zone() {
    // Java 版と同様、DB の CURRENT_TIMESTAMP とアプリの LocalDateTime.now() が同じタイムゾーンになる
    let test_db = common::start_postgres().await;
    let pool = db::connect(&test_db.config).await.unwrap();
    let db_now: time::PlainDateTime = sqlx::query_scalar("SELECT CURRENT_TIMESTAMP::timestamp")
        .fetch_one(&pool)
        .await
        .unwrap();
    let app_now = app::util::json_time::now_local();
    assert!(
        (app_now - db_now).whole_seconds().abs() < 60,
        "db={db_now} app={app_now}"
    );
}

#[tokio::test]
async fn connect_fails_for_invalid_url() {
    let test_db = common::start_postgres().await;
    let mut config = test_db.config.clone();
    config.url = "postgres://localhost:notaport/appdb".into();
    assert!(db::connect(&config).await.is_err());
}

#[tokio::test]
async fn set_session_time_zone_rejects_unknown_zone() {
    use sqlx::Connection;

    let test_db = common::start_postgres().await;
    let mut conn = sqlx::PgConnection::connect_with(&db::connect_options(&test_db.config).unwrap())
        .await
        .unwrap();
    db::set_session_time_zone(&mut conn, "Asia/Tokyo").await.unwrap();
    assert!(db::set_session_time_zone(&mut conn, "Invalid/Zone").await.is_err());
}
