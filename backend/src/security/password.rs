//! パスワードのハッシュ化と照合 (Java 版 `PepperPasswordEncoder` + `Argon2PasswordEncoder` 相当)。
//!
//! 保存形式: `<Base64(32 バイトのアプリソルト)>:<argon2id の PHC 文字列>`。
//! Argon2id に渡すのは `pepper + appSalt + 平文` の UTF-8 バイト列。

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::util::validation::rules::is_java_blank;

const APP_SALT_BYTES: usize = 32;
const DELIMITER: char = ':';

pub struct PasswordEncoder {
    pepper: String,
    argon2: Argon2<'static>,
}

impl PasswordEncoder {
    /// Java 版と同じパラメーター: saltLength=16, hashLength=32, parallelism=1, memory=65536 KiB, iterations=3
    #[allow(clippy::expect_used)] // 固定値のためエラーにならない (テストで生成を確認している)
    pub fn new(pepper: impl Into<String>) -> Self {
        let params = Params::new(65_536, 3, 1, Some(32)).expect("Argon2 のパラメーター");
        Self {
            pepper: pepper.into(),
            argon2: Argon2::new(Algorithm::Argon2id, Version::V0x13, params),
        }
    }

    /// ハッシュ化する。CPU とメモリ (64 MiB) を使う重い処理なので、非同期処理からは
    /// `spawn_blocking` などで呼ぶこと。
    #[allow(clippy::expect_used)] // 16 バイトのソルトと固定パラメーターではエラーにならない
    pub fn encode(&self, raw_password: &str) -> String {
        let app_salt = STANDARD.encode(rand::random::<[u8; APP_SALT_BYTES]>());
        let argon2_salt: [u8; 16] = rand::random();
        let hash = self
            .argon2
            .hash_password_with_salt(self.peppered(&app_salt, raw_password).as_bytes(), &argon2_salt)
            .expect("Argon2 のハッシュ化");
        format!("{app_salt}{DELIMITER}{hash}")
    }

    /// 照合する。形式が正しくない保存値は (例外にせず) 不一致とする。
    /// ハッシュのパラメーターは保存値の PHC 文字列に書かれたものを使う。
    pub fn matches(&self, raw_password: &str, encoded_password: &str) -> bool {
        let Some((app_salt, hash)) = encoded_password.split_once(DELIMITER) else {
            return false;
        };
        self.argon2
            .verify_password(self.peppered(app_salt, raw_password).as_bytes(), hash)
            .is_ok()
    }

    fn peppered(&self, app_salt: &str, raw_password: &str) -> String {
        format!("{}{app_salt}{raw_password}", self.pepper)
    }
}

/// `hash_password` コマンド (Java 版 `PasswordHasher` + Gradle の hashPassword タスク相当)。
/// 引数は `<パスワード> [ペッパー]`。成功時は 0、使い方の誤りは 1 を返す。
pub fn run_hash_password(args: &[String], out: &mut impl std::io::Write, err: &mut impl std::io::Write) -> i32 {
    let Some(password) = args.first().filter(|p| !is_java_blank(p)) else {
        let _ = writeln!(
            err,
            "使い方: cargo run --bin hash_password -- <パスワード> [<ペッパー>]"
        );
        return 1;
    };
    let pepper = args.get(1).map_or("", String::as_str);
    let _ = writeln!(out, "{}", PasswordEncoder::new(pepper).encode(password));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// testdata/100_dev_testdata.sql の admin のハッシュ (パスワード "Password1!")
    const DEV_ADMIN_HASH: &str = "2YbisKba0yLS9CIbbG/9yLYNRA2AKbbWGLcYGGzJbKc=:$argon2id$v=19$m=65536,t=3,p=1$SMF6w+Vm/FXGQJAHUZiisg$kctwOpyswYSgNHzkNXWTvPhfh9Ckvb9BCs54ZyusP1I";
    const DEV_PEPPER: &str = "dev-pepper-change-in-production";

    #[test]
    fn matches_hashes_generated_by_java_version() {
        let encoder = PasswordEncoder::new(DEV_PEPPER);
        assert!(encoder.matches("Password1!", DEV_ADMIN_HASH));
        assert!(!encoder.matches("password1!", DEV_ADMIN_HASH));
        // ペッパーが違えば一致しない
        assert!(!PasswordEncoder::new("other").matches("Password1!", DEV_ADMIN_HASH));
    }

    #[test]
    fn dev_testdata_hashes_all_match() {
        let sql = include_str!("../../testdata/100_dev_testdata.sql");
        let encoder = PasswordEncoder::new(DEV_PEPPER);
        let hashes: Vec<&str> = sql
            .lines()
            .filter_map(|line| line.trim().strip_prefix('\'')?.strip_suffix("',"))
            .filter(|value| value.contains(":$argon2id$"))
            .collect();
        assert_eq!(hashes.len(), 3);
        for hash in hashes {
            assert!(encoder.matches("Password1!", hash), "{hash}");
        }
    }

    #[test]
    fn encode_produces_java_compatible_format() {
        let encoder = PasswordEncoder::new("test-pepper");
        let encoded = encoder.encode("Secret1!");
        let (app_salt, hash) = encoded.split_once(':').unwrap();
        assert_eq!(STANDARD.decode(app_salt).unwrap().len(), 32);
        assert!(hash.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "{hash}");
        assert!(encoder.matches("Secret1!", &encoded));
        assert!(!encoder.matches("Secret2!", &encoded));
        // 毎回ソルトが変わる
        assert_ne!(encoder.encode("Secret1!"), encoded);
    }

    #[test]
    fn malformed_encoded_password_does_not_match() {
        let encoder = PasswordEncoder::new("p");
        assert!(!encoder.matches("x", "noDelimiterHere"));
        assert!(!encoder.matches("x", "salt:not-a-phc-string"));
        assert!(!encoder.matches("x", ""));
    }

    #[test]
    fn hash_password_command() {
        let run = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = run_hash_password(&args, &mut out, &mut err);
            (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
        };
        let (code, _, err) = run(&[]);
        assert_eq!(code, 1);
        assert!(err.contains("使い方"));
        assert_eq!(run(&[" "]).0, 1);

        let (code, out, _) = run(&["Password1!", DEV_PEPPER]);
        assert_eq!(code, 0);
        assert!(PasswordEncoder::new(DEV_PEPPER).matches("Password1!", out.trim()));
        let (code, out, _) = run(&["Password1!"]);
        assert_eq!(code, 0);
        assert!(PasswordEncoder::new("").matches("Password1!", out.trim()));
    }
}
