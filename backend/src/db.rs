//! DB 接続とマイグレーション (Java 版 DataSource / MyBatisConfig / FlywayConfig 相当)。

use sqlx::PgPool;
use sqlx::migrate::MigrateError;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

use crate::config::DbConfig;

/// SQL の実行タイムアウト (MyBatis の defaultStatementTimeout = 30 秒)
const STATEMENT_TIMEOUT: &str = "30s";

/// 接続オプションを作る。
pub fn connect_options(db: &DbConfig) -> Result<PgConnectOptions, sqlx::Error> {
    let options: PgConnectOptions = db.url.parse()?;
    Ok(options
        .username(&db.username)
        .password(&db.password)
        .options([("statement_timeout", STATEMENT_TIMEOUT)]))
}

/// アプリのローカルタイムゾーン名。JVM と同様に環境変数 TZ を優先し、次にシステム設定を見る。
pub fn local_time_zone() -> String {
    resolve_time_zone(std::env::var("TZ").ok(), iana_time_zone::get_timezone().ok())
}

fn resolve_time_zone(tz_env: Option<String>, detected: Option<String>) -> String {
    tz_env
        .map(|tz| tz.trim_start_matches(':').to_owned())
        .filter(|tz| !tz.is_empty())
        .or(detected)
        .unwrap_or_else(|| "UTC".to_owned())
}

/// 接続プールを作る (起動時に接続できなければエラー)。
///
/// PgJDBC は接続時にセッションの TimeZone を JVM の既定タイムゾーンにするため、Java 版では
/// `CURRENT_TIMESTAMP` がアプリのローカル時刻で TIMESTAMP 列に入る。sqlx は起動パラメーターで
/// TimeZone=UTC を送る (options での指定も上書きされる) ため、接続直後に設定し直す。
pub async fn connect(db: &DbConfig) -> Result<PgPool, sqlx::Error> {
    connect_with_time_zone(db, local_time_zone()).await
}

/// タイムゾーンを指定して接続プールを作る。
pub async fn connect_with_time_zone(db: &DbConfig, time_zone: String) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .after_connect(move |conn, _meta| {
            let time_zone = time_zone.clone();
            Box::pin(async move {
                sqlx::query("SELECT set_config('TimeZone', $1, false)")
                    .bind(time_zone)
                    .execute(conn)
                    .await?;
                Ok(())
            })
        })
        .connect_with(connect_options(db)?)
        .await
}

/// マイグレーションを適用する。`apply_testdata` が true なら開発用初期データも適用する。
///
/// 2 つのマイグレーションが同じ履歴テーブル (_sqlx_migrations) を使うため、
/// 互いに相手の適用済みバージョンを「ファイルが無い」と判定しないよう `ignore_missing` を有効にする。
/// Flyway の repair() に相当する処理はしない (チェックサムが変わっていればエラー)。
pub async fn migrate(pool: &PgPool, apply_testdata: bool) -> Result<(), MigrateError> {
    let mut migrations = sqlx::migrate!("./migrations");
    migrations.set_ignore_missing(true);
    migrations.run(pool).await?;

    if apply_testdata {
        let mut testdata = sqlx::migrate!("./testdata");
        testdata.set_ignore_missing(true);
        testdata.run(pool).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_config(url: &str) -> DbConfig {
        DbConfig {
            url: url.into(),
            username: "appuser".into(),
            password: "apppassword".into(),
        }
    }

    #[test]
    fn connect_options_set_credentials_and_timeout() {
        let options = connect_options(&db_config("postgres://db.example:5433/appdb")).unwrap();
        assert_eq!(options.get_host(), "db.example");
        assert_eq!(options.get_port(), 5433);
        assert_eq!(options.get_database(), Some("appdb"));
        assert_eq!(options.get_username(), "appuser");
        assert_eq!(options.get_options(), Some("-c statement_timeout=30s"));
    }

    #[test]
    fn connect_options_reject_invalid_url() {
        assert!(connect_options(&db_config("postgres://localhost:notaport/appdb")).is_err());
    }

    #[test]
    fn resolve_time_zone_prefers_tz_env() {
        assert_eq!(
            resolve_time_zone(Some("Asia/Tokyo".into()), Some("UTC".into())),
            "Asia/Tokyo"
        );
        assert_eq!(resolve_time_zone(Some(":Asia/Tokyo".into()), None), "Asia/Tokyo");
        assert_eq!(
            resolve_time_zone(Some(String::new()), Some("Europe/Paris".into())),
            "Europe/Paris"
        );
        assert_eq!(resolve_time_zone(None, Some("Europe/Paris".into())), "Europe/Paris");
        assert_eq!(resolve_time_zone(None, None), "UTC");
    }

    #[test]
    fn local_time_zone_is_not_empty() {
        assert!(!local_time_zone().is_empty());
    }
}
