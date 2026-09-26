//! 設定の読み込み (Java 版 application*.yml + 環境変数 相当)。
//!
//! `config/application.toml` → `config/application-{profile}.toml` → 環境変数 の順に上書きする。
//! TOML はバイナリに埋め込む (Java 版がクラスパスの yml を読むのと同様に、カレントディレクトリに依存しない)。

use serde::Deserialize;

use crate::util::locale::Locale;

const BASE_TOML: &str = include_str!("../config/application.toml");
const DEV_TOML: &str = include_str!("../config/application-dev.toml");
const TEST_TOML: &str = include_str!("../config/application-test.toml");

/// 実行プロファイル (Spring Profile 相当)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Dev,
    Test,
    /// `APP_PROFILE` 未設定。Spring と同様、未知のプロファイル名もこれ (共通設定のみ) として扱う。
    Prod,
}

impl Profile {
    fn from_env(value: Option<&str>) -> Self {
        match value {
            Some("dev") => Self::Dev,
            Some("test") => Self::Test,
            _ => Self::Prod,
        }
    }

    fn toml(self) -> Option<&'static str> {
        match self {
            Self::Dev => Some(DEV_TOML),
            Self::Test => Some(TEST_TOML),
            Self::Prod => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbConfig {
    /// `postgres://host:port/dbname` 形式
    pub url: String,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionConfig {
    /// アイドルタイムアウト (秒)
    pub timeout_secs: u64,
    pub cookie_secure: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub profile: Profile,
    pub server_port: u16,
    pub db: DbConfig,
    pub session: SessionConfig,
    pub pepper: String,
    /// アプリの手前にある信頼できるリバースプロキシの段数。0 = X-Forwarded-For を信用しない
    pub trusted_proxy_count: usize,
    /// Accept-Language が無い / 日英以外のときに使う言語
    pub default_locale: Locale,
    pub apply_testdata: bool,
    /// tracing の EnvFilter 形式
    pub log_filter: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("設定ファイルの読み込みに失敗しました: {0}")]
    Toml(String),
    #[error("環境変数 {name} の値が正しくありません: {value}")]
    InvalidEnv { name: &'static str, value: String },
    #[error("設定 {0} がありません")]
    Missing(&'static str),
}

/// TOML の各層。未指定の項目は下の層の値を引き継ぐ。
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    #[serde(default)]
    server: ServerLayer,
    #[serde(default)]
    db: DbLayer,
    #[serde(default)]
    session: SessionLayer,
    #[serde(default)]
    security: SecurityLayer,
    #[serde(default)]
    migration: MigrationLayer,
    #[serde(default)]
    logging: LoggingLayer,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerLayer {
    port: Option<u16>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DbLayer {
    url: Option<String>,
    username: Option<String>,
    password: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionLayer {
    timeout: Option<u64>,
    cookie_secure: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SecurityLayer {
    pepper: Option<String>,
    trusted_proxy_count: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct MigrationLayer {
    apply_testdata: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoggingLayer {
    filter: Option<String>,
}

impl Layer {
    fn parse(toml_text: &str) -> Result<Self, ConfigError> {
        toml::from_str(toml_text).map_err(|e| ConfigError::Toml(e.to_string()))
    }

    /// バイナリに埋め込んだ TOML を読む。内容はテスト (`embedded_toml_files_are_valid`) で検証済みのため、
    /// 解析に失敗するのはプログラムの誤りとして panic させる。
    #[allow(clippy::expect_used)]
    fn embedded(toml_text: &str) -> Self {
        Self::parse(toml_text).expect("埋め込み設定ファイルの形式が正しくありません")
    }

    /// `other` で指定された項目だけ上書きする。
    fn merge(&mut self, other: Self) {
        fn set<T>(target: &mut Option<T>, value: Option<T>) {
            if value.is_some() {
                *target = value;
            }
        }
        set(&mut self.server.port, other.server.port);
        set(&mut self.db.url, other.db.url);
        set(&mut self.db.username, other.db.username);
        set(&mut self.db.password, other.db.password);
        set(&mut self.session.timeout, other.session.timeout);
        set(&mut self.session.cookie_secure, other.session.cookie_secure);
        set(&mut self.security.pepper, other.security.pepper);
        set(
            &mut self.security.trusted_proxy_count,
            other.security.trusted_proxy_count,
        );
        set(&mut self.migration.apply_testdata, other.migration.apply_testdata);
        set(&mut self.logging.filter, other.logging.filter);
    }
}

fn parse_env<T: std::str::FromStr>(name: &'static str, value: Option<String>) -> Result<Option<T>, ConfigError> {
    value
        .map(|v| v.parse::<T>().map_err(|_| ConfigError::InvalidEnv { name, value: v }))
        .transpose()
}

impl AppConfig {
    /// 実際の環境変数とシステムロケールから読み込む。
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::load(|name| std::env::var(name).ok(), sys_locale::get_locale().as_deref())
    }

    /// 環境変数の取得関数とシステムロケールを受け取って読み込む (テストで差し替えられるようにするため)。
    pub fn load(env: impl Fn(&str) -> Option<String>, system_locale: Option<&str>) -> Result<Self, ConfigError> {
        let profile = Profile::from_env(env("APP_PROFILE").as_deref());

        let mut layer = Layer::embedded(BASE_TOML);
        if let Some(profile_toml) = profile.toml() {
            layer.merge(Layer::embedded(profile_toml));
        }
        layer.merge(Layer {
            server: ServerLayer {
                port: parse_env("SERVER_PORT", env("SERVER_PORT"))?,
            },
            db: DbLayer {
                url: env("DB_URL"),
                username: env("DB_USERNAME"),
                password: env("DB_PASSWORD"),
            },
            session: SessionLayer {
                timeout: parse_env("SESSION_TIMEOUT", env("SESSION_TIMEOUT"))?,
                cookie_secure: parse_env("SESSION_COOKIE_SECURE", env("SESSION_COOKIE_SECURE"))?,
            },
            security: SecurityLayer {
                pepper: env("APP_PEPPER"),
                trusted_proxy_count: parse_env("TRUSTED_PROXY_COUNT", env("TRUSTED_PROXY_COUNT"))?,
            },
            migration: MigrationLayer {
                apply_testdata: parse_env("APPLY_TESTDATA", env("APPLY_TESTDATA"))?,
            },
            logging: LoggingLayer {
                filter: env("RUST_LOG"),
            },
        });

        let default_locale = match env("APP_DEFAULT_LOCALE") {
            Some(value) => Locale::from_tag(&value).ok_or(ConfigError::InvalidEnv {
                name: "APP_DEFAULT_LOCALE",
                value,
            })?,
            None => Locale::from_system(system_locale),
        };

        Self::resolve(layer, profile, default_locale)
    }

    /// 重ね合わせた結果から、必須項目がそろっているか確認して設定を作る。
    fn resolve(layer: Layer, profile: Profile, default_locale: Locale) -> Result<Self, ConfigError> {
        fn required<T>(value: Option<T>, name: &'static str) -> Result<T, ConfigError> {
            value.ok_or(ConfigError::Missing(name))
        }
        Ok(Self {
            profile,
            server_port: required(layer.server.port, "server.port")?,
            db: DbConfig {
                url: required(layer.db.url, "db.url")?,
                username: required(layer.db.username, "db.username")?,
                password: required(layer.db.password, "db.password")?,
            },
            session: SessionConfig {
                timeout_secs: required(layer.session.timeout, "session.timeout")?,
                cookie_secure: required(layer.session.cookie_secure, "session.cookie_secure")?,
            },
            pepper: required(layer.security.pepper, "security.pepper (環境変数 APP_PEPPER)")?,
            trusted_proxy_count: required(layer.security.trusted_proxy_count, "security.trusted_proxy_count")?,
            default_locale,
            apply_testdata: required(layer.migration.apply_testdata, "migration.apply_testdata")?,
            log_filter: required(layer.logging.filter, "logging.filter")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn load(vars: &[(&str, &str)], system_locale: Option<&str>) -> Result<AppConfig, ConfigError> {
        let vars: HashMap<String, String> = vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        AppConfig::load(|name| vars.get(name).cloned(), system_locale)
    }

    #[test]
    fn dev_profile_uses_dev_defaults() {
        let config = load(&[("APP_PROFILE", "dev")], Some("ja_JP.UTF-8")).unwrap();
        assert_eq!(
            config,
            AppConfig {
                profile: Profile::Dev,
                server_port: 8080,
                db: DbConfig {
                    url: "postgres://localhost:5433/appdb".into(),
                    username: "appuser".into(),
                    password: "apppassword".into(),
                },
                session: SessionConfig {
                    timeout_secs: 1800,
                    cookie_secure: false,
                },
                pepper: "dev-pepper-change-in-production".into(),
                trusted_proxy_count: 0,
                default_locale: Locale::Ja,
                apply_testdata: true,
                log_filter: "info,app=debug,sqlx=debug,tower_http=debug".into(),
            }
        );
    }

    #[test]
    fn test_profile_uses_test_pepper() {
        let config = load(&[("APP_PROFILE", "test")], None).unwrap();
        assert_eq!(config.profile, Profile::Test);
        assert_eq!(config.pepper, "test-pepper-value");
        assert!(config.session.cookie_secure);
        assert!(!config.apply_testdata);
        assert_eq!(config.log_filter, "warn,app=info");
        assert_eq!(config.default_locale, Locale::En);
    }

    #[test]
    fn prod_requires_pepper() {
        assert_eq!(
            load(&[], None),
            Err(ConfigError::Missing("security.pepper (環境変数 APP_PEPPER)"))
        );
        // 未知のプロファイル名は共通設定のみ (Spring と同様)
        assert_eq!(
            load(&[("APP_PROFILE", "staging")], None),
            Err(ConfigError::Missing("security.pepper (環境変数 APP_PEPPER)"))
        );
    }

    #[test]
    fn prod_with_pepper_uses_secure_defaults() {
        let config = load(&[("APP_PEPPER", "secret")], None).unwrap();
        assert_eq!(config.profile, Profile::Prod);
        assert_eq!(config.pepper, "secret");
        assert!(config.session.cookie_secure);
        assert!(!config.apply_testdata);
        assert_eq!(config.log_filter, "info");
    }

    #[test]
    fn env_vars_override_files() {
        let config = load(
            &[
                ("APP_PROFILE", "dev"),
                ("SERVER_PORT", "8081"),
                ("DB_URL", "postgres://db:5432/other"),
                ("DB_USERNAME", "u"),
                ("DB_PASSWORD", "p"),
                ("SESSION_TIMEOUT", "60"),
                ("SESSION_COOKIE_SECURE", "true"),
                ("APP_PEPPER", "env-pepper"),
                ("TRUSTED_PROXY_COUNT", "2"),
                ("APPLY_TESTDATA", "true"),
                ("APP_DEFAULT_LOCALE", "en"),
                ("RUST_LOG", "debug"),
            ],
            Some("ja_JP.UTF-8"),
        )
        .unwrap();
        assert_eq!(config.server_port, 8081);
        assert_eq!(
            config.db,
            DbConfig {
                url: "postgres://db:5432/other".into(),
                username: "u".into(),
                password: "p".into(),
            }
        );
        assert_eq!(
            config.session,
            SessionConfig {
                timeout_secs: 60,
                cookie_secure: true,
            }
        );
        assert_eq!(config.pepper, "env-pepper");
        assert_eq!(config.trusted_proxy_count, 2);
        assert!(config.apply_testdata);
        assert_eq!(config.default_locale, Locale::En);
        assert_eq!(config.log_filter, "debug");
    }

    #[test]
    fn empty_pepper_is_allowed() {
        // Spring でも APP_PEPPER= (空文字) は空のペッパーとして扱われる
        let config = load(&[("APP_PEPPER", "")], None).unwrap();
        assert_eq!(config.pepper, "");
    }

    #[test]
    fn invalid_env_values_are_rejected() {
        for (name, value) in [
            ("SERVER_PORT", "http"),
            ("SESSION_TIMEOUT", "30m"),
            ("SESSION_COOKIE_SECURE", "yes"),
            ("TRUSTED_PROXY_COUNT", "many"),
            ("APPLY_TESTDATA", "sometimes"),
            ("APP_DEFAULT_LOCALE", "fr"),
        ] {
            assert_eq!(
                load(&[("APP_PROFILE", "dev"), (name, value)], None),
                Err(ConfigError::InvalidEnv {
                    name,
                    value: value.into()
                })
            );
        }
    }

    #[test]
    fn invalid_toml_is_reported() {
        for text in ["[server]\nport = \"x\"", "[unknown]"] {
            let error = Layer::parse(text).unwrap_err().to_string();
            assert!(error.starts_with("設定ファイルの読み込みに失敗しました"), "{error}");
        }
    }

    #[test]
    fn embedded_toml_files_are_valid() {
        for text in [BASE_TOML, DEV_TOML, TEST_TOML] {
            assert!(Layer::parse(text).is_ok());
        }
    }

    #[test]
    fn each_missing_value_is_reported() {
        type Clear = fn(&mut Layer);
        let cases: [(Clear, &str); 10] = [
            (|l| l.server.port = None, "server.port"),
            (|l| l.db.url = None, "db.url"),
            (|l| l.db.username = None, "db.username"),
            (|l| l.db.password = None, "db.password"),
            (|l| l.session.timeout = None, "session.timeout"),
            (|l| l.session.cookie_secure = None, "session.cookie_secure"),
            (|l| l.security.pepper = None, "security.pepper (環境変数 APP_PEPPER)"),
            (
                |l| l.security.trusted_proxy_count = None,
                "security.trusted_proxy_count",
            ),
            (|l| l.migration.apply_testdata = None, "migration.apply_testdata"),
            (|l| l.logging.filter = None, "logging.filter"),
        ];
        for (clear, name) in cases {
            let mut layer = Layer::embedded(BASE_TOML);
            layer.merge(Layer::embedded(DEV_TOML));
            clear(&mut layer);
            assert_eq!(
                AppConfig::resolve(layer, Profile::Dev, Locale::Ja),
                Err(ConfigError::Missing(name))
            );
        }
    }

    #[test]
    fn from_env_reads_process_environment() {
        // 結果は実行環境の環境変数に依存するため、呼び出せることだけ確認する
        let _ = AppConfig::from_env();
    }
}
