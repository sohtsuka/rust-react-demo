//! CPU を使う処理 (パスワードハッシュなど) の実行。

/// CPU を使う処理を、非同期ランタイムのワーカーを塞がずに実行する。処理中の panic は呼び出し側で再送出する。
pub async fn run_blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    // Err 側は `!` (panic の再送出) なので分岐せずに取り出せる
    let Ok(value) = tokio::task::spawn_blocking(f).await.map_err(resume_panic);
    value
}

fn resume_panic(error: tokio::task::JoinError) -> ! {
    std::panic::resume_unwind(error.into_panic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn returns_value() {
        assert_eq!(run_blocking(|| 1 + 1).await, 2);
    }

    #[tokio::test]
    #[should_panic(expected = "boom")]
    async fn propagates_panics() {
        run_blocking::<()>(|| panic!("boom")).await;
    }
}
