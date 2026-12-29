//! ログ出力の初期化 (Java 版 logback-spring.xml 相当)。

use std::io::IsTerminal;

use time::macros::format_description;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::time::LocalTime;

use crate::config::{AppConfig, Profile};

#[derive(Debug, thiserror::Error)]
pub enum LoggingError {
    #[error("ログフィルターの指定が正しくありません: {0}")]
    Filter(String),
    #[error("ログの初期化に失敗しました: {0}")]
    Init(String),
}

/// グローバルなログ出力を設定する。dev は時刻のみ、それ以外は日付付きの書式にする。
pub fn init(config: &AppConfig) -> Result<(), LoggingError> {
    let filter = EnvFilter::try_new(&config.log_filter).map_err(|e| LoggingError::Filter(e.to_string()))?;
    let time_format = if config.profile == Profile::Dev {
        format_description!("[hour]:[minute]:[second].[subsecond digits:3]")
    } else {
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second].[subsecond digits:3]")
    };
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_timer(LocalTime::new(time_format))
        .with_thread_names(true)
        // ファイルやパイプへの出力には色の制御コードを入れない
        .with_ansi(std::io::stdout().is_terminal())
        .try_init()
        .map_err(|e| LoggingError::Init(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(profile: &str, filter: &str) -> AppConfig {
        AppConfig::load(
            |name| match name {
                "APP_PROFILE" => Some(profile.to_owned()),
                "APP_PEPPER" => Some("p".to_owned()),
                "RUST_LOG" => Some(filter.to_owned()),
                _ => None,
            },
            None,
        )
        .unwrap()
    }

    #[test]
    fn init_rejects_invalid_filter() {
        let error = init(&config("dev", "app=notalevel")).unwrap_err().to_string();
        assert!(error.starts_with("ログフィルターの指定が正しくありません"), "{error}");
    }

    #[test]
    fn init_succeeds_once() {
        // グローバル設定はプロセスで 1 度だけ。2 回目 (本番書式) はエラーになる
        init(&config("dev", "info")).unwrap();
        let error = init(&config("", "info")).unwrap_err().to_string();
        assert!(error.starts_with("ログの初期化に失敗しました"), "{error}");
    }
}
