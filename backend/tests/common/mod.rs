//! 結合テスト共通: testcontainers で PostgreSQL を起動する。

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)] // テストコード

use app::config::DbConfig;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::core::IntoContainerPort;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

/// PostgreSQL 18.7 のコンテナ。値が破棄されるとコンテナも停止・削除される。
pub struct TestDb {
    pub container: ContainerAsync<Postgres>,
    pub config: DbConfig,
}

pub async fn start_postgres() -> TestDb {
    // Postgres モジュールはイメージの EXPOSE に頼ってポートを公開するが、Podman の互換 API では
    // 公開されないため、空いているホストポートを選んで明示的にマッピングする
    let host_port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .unwrap()
        .port();
    let container = Postgres::default()
        .with_tag("18.7")
        .with_mapped_port(host_port, 5432.tcp())
        .start()
        .await
        .expect("PostgreSQL コンテナの起動に失敗しました (Docker / Podman のソケットを確認してください)");
    let config = DbConfig {
        url: format!("postgres://127.0.0.1:{host_port}/postgres"),
        username: "postgres".into(),
        password: "postgres".into(),
    };
    TestDb { container, config }
}

/// コンテナを起動し、マイグレーション (testdata なし) を適用した接続プールを返す。
pub async fn migrated_pool() -> (TestDb, sqlx::PgPool) {
    let test_db = start_postgres().await;
    let pool = app::db::connect(&test_db.config).await.unwrap();
    app::db::migrate(&pool, false).await.unwrap();
    (test_db, pool)
}
