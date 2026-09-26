//! パスワードのハッシュを生成する (Java 版 `./gradlew hashPassword` 相当)。
//!
//! 使い方: cargo run --bin hash_password -- <パスワード> [<ペッパー>]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = app::security::password::run_hash_password(&args, &mut std::io::stdout(), &mut std::io::stderr());
    if code == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
