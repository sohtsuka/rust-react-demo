//! 認証と認可 (Java 版 `CustomUserDetailsService` / `CustomUserDetails` / `DaoAuthenticationProvider` /
//! `@PreAuthorize` 相当)。

use std::sync::Arc;

use chrono::NaiveDateTime;
use tokio::sync::OnceCell;

use crate::exception::AppError;
use crate::model::entity::User;
use crate::model::enums::UserRole;
use crate::repository::UserStore;
use crate::security::password::PasswordEncoder;
use crate::util::json_time;

/// 認証の失敗理由。
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// ユーザーが存在しない、またはパスワードが違う (`BadCredentialsException`)
    #[error("bad credentials")]
    BadCredentials,
    /// ロック中 (`LockedException`)
    #[error("locked")]
    Locked,
    /// 無効化されている (`DisabledException`)
    #[error("disabled")]
    Disabled,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Spring Security がユーザー不在時のダミー照合に使う平文と同じ値
const USER_NOT_FOUND_PASSWORD: &str = "userNotFoundPassword";

pub struct AuthManager {
    store: Arc<dyn UserStore>,
    encoder: Arc<PasswordEncoder>,
    /// ユーザー不在時のタイミング攻撃対策に使うハッシュ (初回の認証時に作る)
    dummy_hash: OnceCell<String>,
}

impl AuthManager {
    pub fn new(store: Arc<dyn UserStore>, encoder: Arc<PasswordEncoder>) -> Self {
        Self {
            store,
            encoder,
            dummy_hash: OnceCell::new(),
        }
    }

    /// ユーザー名とパスワードで認証する。判定の順序は Spring の `DaoAuthenticationProvider` と同じ:
    /// ユーザーの読み込み → ロック → 無効 → パスワード。ロック・無効はパスワードより先に判定される。
    pub async fn authenticate(&self, username: &str, password: &str) -> Result<User, AuthError> {
        let user = {
            let mut repo = self.store.begin().await?;
            repo.find_by_username(username).await?
        };
        let Some(user) = user else {
            // ユーザーが存在しない場合も同程度の時間がかかるよう、ダミーのハッシュで照合する
            let encoder = Arc::clone(&self.encoder);
            let dummy = self
                .dummy_hash
                .get_or_init(|| async move { run_blocking(move || encoder.encode(USER_NOT_FOUND_PASSWORD)).await })
                .await
                .clone();
            self.password_matches(password, dummy).await;
            return Err(AuthError::BadCredentials);
        };
        if is_locked(&user, json_time::now_local()) {
            return Err(AuthError::Locked);
        }
        if !user.enabled {
            return Err(AuthError::Disabled);
        }
        if !self.password_matches(password, user.password.clone()).await {
            return Err(AuthError::BadCredentials);
        }
        Ok(user)
    }

    async fn password_matches(&self, password: &str, encoded: String) -> bool {
        let encoder = Arc::clone(&self.encoder);
        let password = password.to_owned();
        run_blocking(move || encoder.matches(&password, &encoded)).await
    }
}

/// CPU を使う処理を非同期ランタイムのワーカーを塞がずに実行する。
async fn run_blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    // Err 側は `!` (panic の再送出) なので分岐せずに取り出せる
    let Ok(value) = tokio::task::spawn_blocking(f).await.map_err(resume_panic);
    value
}

/// ブロッキング処理の中で起きた panic を呼び出し側で再送出する。
fn resume_panic(error: tokio::task::JoinError) -> ! {
    std::panic::resume_unwind(error.into_panic())
}

/// `CustomUserDetails#isAccountNonLocked` の否定: ロック期限が現在時刻より前でなければロック中。
pub fn is_locked(user: &User, now: NaiveDateTime) -> bool {
    user.locked_until.is_some_and(|until| until >= now)
}

/// ログイン中のユーザー。セキュリティのミドルウェアが認証済みのリクエストにだけ付ける。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentUser(pub User);

/// リクエストのセッション情報。ハンドラー (ログイン・ログアウト) がセッションを操作するのに使う。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CurrentSession {
    pub id: Option<String>,
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for CurrentUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Self>().cloned().ok_or(AppError::Unauthorized)
    }
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for CurrentSession {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(parts.extensions.get::<Self>().cloned().unwrap_or_default())
    }
}

/// メソッドレベルの認可 (`@PreAuthorize("hasRole(...)")` / `hasAnyRole(...)`)。
/// Spring と同じく本文の解析・バリデーションの後に判定するため、ハンドラーの本体の先頭で呼ぶ。
pub fn require_any_role(user: &CurrentUser, roles: &[UserRole]) -> Result<(), AppError> {
    if roles.contains(&user.0.role) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;
    use crate::test_support::fixtures::user;

    #[test]
    fn lock_state_follows_locked_until() {
        let now = json_time::now_local();
        let mut u = user("u", UserRole::User);
        assert!(!is_locked(&u, now));
        u.locked_until = Some(now - TimeDelta::minutes(1));
        assert!(!is_locked(&u, now));
        u.locked_until = Some(now);
        assert!(is_locked(&u, now));
        u.locked_until = Some(now + TimeDelta::minutes(30));
        assert!(is_locked(&u, now));
    }

    #[test]
    fn require_any_role_checks_membership() {
        let admin = CurrentUser(user("a", UserRole::Admin));
        let manager = CurrentUser(user("m", UserRole::Manager));
        assert!(require_any_role(&admin, &[UserRole::Admin]).is_ok());
        assert!(require_any_role(&manager, &[UserRole::Admin, UserRole::Manager]).is_ok());
        assert_eq!(require_any_role(&manager, &[UserRole::Admin]), Err(AppError::Forbidden));
    }

    #[tokio::test]
    #[should_panic(expected = "boom")]
    async fn run_blocking_propagates_panics() {
        run_blocking::<()>(|| panic!("boom")).await;
    }

    mod authenticate {
        use super::*;
        use crate::test_support::fake_user_store::FakeUserStore;

        const PEPPER: &str = "test-pepper-value";

        fn manager(store: &FakeUserStore) -> AuthManager {
            AuthManager::new(Arc::new(store.clone()), Arc::new(PasswordEncoder::new(PEPPER)))
        }

        fn store_with(configure: impl FnOnce(&mut User)) -> FakeUserStore {
            let mut u = user("alice", UserRole::User);
            u.password = PasswordEncoder::new(PEPPER).encode("Password1!");
            configure(&mut u);
            FakeUserStore::with_users(vec![u])
        }

        #[tokio::test]
        async fn succeeds_with_correct_password() {
            let store = store_with(|_| {});
            let user = manager(&store).authenticate("alice", "Password1!").await.unwrap();
            assert_eq!(user.username, "alice");
        }

        #[tokio::test]
        async fn wrong_password_is_bad_credentials() {
            let store = store_with(|_| {});
            let result = manager(&store).authenticate("alice", "wrong").await;
            assert_eq!(result.unwrap_err().to_string(), "bad credentials");
        }

        #[tokio::test]
        async fn unknown_user_is_bad_credentials_after_dummy_check() {
            let store = store_with(|_| {});
            let manager = manager(&store);
            for _ in 0..2 {
                let result = manager.authenticate("nobody", "Password1!").await;
                assert_eq!(result.unwrap_err().to_string(), "bad credentials");
            }
            assert!(manager.dummy_hash.get().is_some());
        }

        #[tokio::test]
        async fn locked_is_checked_before_password_and_enabled() {
            let store = store_with(|u| {
                u.locked_until = Some(json_time::now_local() + TimeDelta::minutes(30));
                u.enabled = false;
            });
            for password in ["Password1!", "wrong"] {
                let result = manager(&store).authenticate("alice", password).await;
                assert_eq!(result.unwrap_err().to_string(), "locked", "{password}");
            }
        }

        #[tokio::test]
        async fn disabled_is_checked_before_password() {
            let store = store_with(|u| u.enabled = false);
            for password in ["Password1!", "wrong"] {
                let result = manager(&store).authenticate("alice", password).await;
                assert_eq!(result.unwrap_err().to_string(), "disabled", "{password}");
            }
        }

        #[tokio::test]
        async fn expired_lock_does_not_block() {
            let store = store_with(|u| u.locked_until = Some(json_time::now_local() - TimeDelta::minutes(1)));
            assert!(manager(&store).authenticate("alice", "Password1!").await.is_ok());
        }

        #[tokio::test]
        async fn database_errors_are_reported() {
            for operation in ["begin", "find_by_username"] {
                let store = store_with(|_| {});
                store.fail_on(operation);
                let result = manager(&store).authenticate("alice", "Password1!").await;
                let error = result.unwrap_err().to_string();
                assert!(error.contains("injected failure"), "{operation}: {error}");
            }
        }

        #[test]
        fn errors_have_messages() {
            assert_eq!(AuthError::BadCredentials.to_string(), "bad credentials");
            assert_eq!(AuthError::Locked.to_string(), "locked");
            assert_eq!(AuthError::Disabled.to_string(), "disabled");
        }
    }
}
