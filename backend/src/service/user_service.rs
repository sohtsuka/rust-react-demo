use std::sync::Arc;

use async_trait::async_trait;
use chrono::TimeDelta;

use crate::exception::{AppError, ErrorCode};
use crate::model::dto::api_response::PagedResponse;
use crate::model::dto::user::{CreateUserRequest, UpdateUserRequest, UserResponse};
use crate::model::entity::NewUser;
use crate::repository::UserStore;
use crate::security::password::PasswordEncoder;
use crate::util::blocking::run_blocking;
use crate::util::json_time;

const MAX_FAILED_ATTEMPTS: i32 = 10;
const LOCK_DURATION_MINUTES: i64 = 30;

/// ユーザー管理 (Java 版 `UserService`)。
#[async_trait]
pub trait UserService: Send + Sync {
    async fn find_all(&self, page: i32, size: i32) -> Result<PagedResponse<UserResponse>, AppError>;
    async fn find_by_id(&self, id: i64) -> Result<UserResponse, AppError>;
    async fn create(&self, request: CreateUserRequest) -> Result<UserResponse, AppError>;
    async fn update(&self, id: i64, request: UpdateUserRequest) -> Result<UserResponse, AppError>;
    async fn delete(&self, id: i64) -> Result<(), AppError>;
    async fn record_login_failure(&self, username: &str) -> Result<(), AppError>;
    async fn reset_login_attempts(&self, username: &str) -> Result<(), AppError>;
}

/// Java 版 `UserServiceImpl`。クラス全体が `@Transactional` なので、メソッドごとに
/// トランザクションを開始し、正常終了時にコミットする (エラー時は破棄してロールバック)。
pub struct UserServiceImpl {
    store: Arc<dyn UserStore>,
    encoder: Arc<PasswordEncoder>,
}

impl UserServiceImpl {
    pub fn new(store: Arc<dyn UserStore>, encoder: Arc<PasswordEncoder>) -> Self {
        Self { store, encoder }
    }
}

fn user_not_found() -> AppError {
    AppError::new(ErrorCode::UserNotFound)
}

/// 直前に書き込んだ行が見つからない (`Optional#orElseThrow` の NoSuchElementException 相当 → 500)。
fn missing_after_write() -> AppError {
    AppError::internal("No value present")
}

#[async_trait]
impl UserService for UserServiceImpl {
    async fn find_all(&self, page: i32, size: i32) -> Result<PagedResponse<UserResponse>, AppError> {
        // Java の int 演算と同じくオーバーフローは折り返す (負の値は DB がエラーにする)
        let offset = page.wrapping_sub(1).wrapping_mul(size);
        let mut repo = self.store.begin().await?;
        let users = repo.find_all(offset, size).await?;
        let total = repo.count().await?;
        repo.commit().await?;
        Ok(PagedResponse::of(
            users.into_iter().map(UserResponse::from).collect(),
            page,
            size,
            total,
        ))
    }

    async fn find_by_id(&self, id: i64) -> Result<UserResponse, AppError> {
        let mut repo = self.store.begin().await?;
        let user = repo.find_by_id(id).await?.ok_or_else(user_not_found)?;
        repo.commit().await?;
        Ok(user.into())
    }

    async fn create(&self, request: CreateUserRequest) -> Result<UserResponse, AppError> {
        let mut repo = self.store.begin().await?;
        if repo.exists_by_username(&request.username).await? {
            return Err(AppError::new(ErrorCode::UsernameAlreadyExists));
        }
        if repo.exists_by_email(&request.email).await? {
            return Err(AppError::new(ErrorCode::EmailAlreadyExists));
        }
        let encoder = Arc::clone(&self.encoder);
        let raw_password = request.password;
        let password = run_blocking(move || encoder.encode(&raw_password)).await;
        let id = repo
            .insert(&NewUser {
                username: request.username,
                email: request.email,
                password,
                role: request.role,
                enabled: true,
                failed_login_attempts: 0,
            })
            .await?;
        // INSERT は created_at / updated_at を DB 側で設定するため再取得する
        let created = repo.find_by_id(id).await?.ok_or_else(missing_after_write)?;
        repo.commit().await?;
        Ok(created.into())
    }

    async fn update(&self, id: i64, request: UpdateUserRequest) -> Result<UserResponse, AppError> {
        let mut repo = self.store.begin().await?;
        let mut user = repo.find_by_id(id).await?.ok_or_else(user_not_found)?;

        if let Some(username) = request.username.filter(|name| *name != user.username) {
            if repo.exists_by_username(&username).await? {
                return Err(AppError::new(ErrorCode::UsernameAlreadyExists));
            }
            user.username = username;
        }
        if let Some(email) = request.email.filter(|email| *email != user.email) {
            if repo.exists_by_email(&email).await? {
                return Err(AppError::new(ErrorCode::EmailAlreadyExists));
            }
            user.email = email;
        }
        if let Some(role) = request.role {
            user.role = role;
        }
        if let Some(enabled) = request.enabled {
            user.enabled = enabled;
        }

        repo.update(&user).await?;
        // UPDATE は updated_at を DB 側で設定するため再取得する
        let updated = repo.find_by_id(user.id).await?.ok_or_else(missing_after_write)?;
        repo.commit().await?;
        Ok(updated.into())
    }

    async fn delete(&self, id: i64) -> Result<(), AppError> {
        let mut repo = self.store.begin().await?;
        if repo.find_by_id(id).await?.is_none() {
            return Err(user_not_found());
        }
        repo.delete_by_id(id).await?;
        repo.commit().await?;
        Ok(())
    }

    async fn record_login_failure(&self, username: &str) -> Result<(), AppError> {
        let mut repo = self.store.begin().await?;
        if let Some(user) = repo.find_by_username(username).await? {
            // 加算前の値 + 1 で判定する (ロック期限切れ後も失敗回数はリセットされていない)
            let new_attempts = user.failed_login_attempts + 1;
            repo.increment_failed_login_attempts(username).await?;
            if new_attempts >= MAX_FAILED_ATTEMPTS {
                let locked_until = json_time::now_local() + TimeDelta::minutes(LOCK_DURATION_MINUTES);
                repo.lock_account(username, json_time::round_to_micros(locked_until))
                    .await?;
            }
        }
        repo.commit().await?;
        Ok(())
    }

    async fn reset_login_attempts(&self, username: &str) -> Result<(), AppError> {
        let mut repo = self.store.begin().await?;
        repo.reset_failed_login_attempts(username).await?;
        repo.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::enums::UserRole;
    use crate::test_support::fake_user_store::FakeUserStore;
    use crate::test_support::fixtures::user;

    const PEPPER: &str = "test-pepper-value";

    fn service(store: &FakeUserStore) -> UserServiceImpl {
        UserServiceImpl::new(Arc::new(store.clone()), Arc::new(PasswordEncoder::new(PEPPER)))
    }

    fn store() -> FakeUserStore {
        FakeUserStore::with_users(vec![user("alice", UserRole::User), user("bob", UserRole::Manager)])
    }

    fn create_request(username: &str, email: &str) -> CreateUserRequest {
        CreateUserRequest {
            username: username.into(),
            email: email.into(),
            password: "Password1!".into(),
            role: UserRole::User,
        }
    }

    fn code(error: &AppError) -> &'static str {
        match error {
            AppError::App { code, .. } => code.code(),
            AppError::Internal(_) => "INTERNAL",
            _ => "OTHER",
        }
    }

    #[tokio::test]
    async fn find_all_pages_and_counts() {
        let store = store();
        let page = service(&store).find_all(1, 1).await.unwrap();
        assert_eq!(page.data.len(), 1);
        assert_eq!(page.data[0].username, "alice");
        assert_eq!(
            (
                page.pagination.page,
                page.pagination.size,
                page.pagination.total_elements,
                page.pagination.total_pages
            ),
            (1, 1, 2, 2)
        );
        assert!(store.calls().contains(&"find_all(0, 1)".to_owned()));
        assert_eq!(store.calls().last().unwrap(), "commit");
    }

    #[tokio::test]
    async fn find_all_offset_wraps_like_java_int() {
        let store = store();
        // page=0 → offset=-20 (DB がエラーにする → 500)
        let error = service(&store).find_all(0, 20).await.unwrap_err();
        assert_eq!(code(&error), "INTERNAL");
        // (page-1)*size が int をあふれる場合は折り返す
        let _ = service(&store).find_all(i32::MAX, 3).await;
        assert!(
            store
                .calls()
                .contains(&format!("find_all({}, 3)", (i32::MAX - 1).wrapping_mul(3)))
        );
    }

    #[tokio::test]
    async fn find_by_id_returns_user_or_not_found() {
        let store = store();
        assert_eq!(service(&store).find_by_id(1).await.unwrap().username, "alice");
        assert_eq!(
            code(&service(&store).find_by_id(99).await.unwrap_err()),
            "USER_NOT_FOUND"
        );
    }

    #[tokio::test]
    async fn create_encodes_password_and_returns_reloaded_user() {
        let store = store();
        let created = service(&store)
            .create(create_request("carol", "carol@example.com"))
            .await
            .unwrap();
        assert_eq!(created.username, "carol");
        assert_eq!(created.role, UserRole::User);
        assert!(created.enabled);
        let saved = store.user("carol").unwrap();
        assert!(PasswordEncoder::new(PEPPER).matches("Password1!", &saved.password));
        assert_eq!(saved.failed_login_attempts, 0);
        assert_eq!(store.calls().last().unwrap(), "commit");
    }

    #[tokio::test]
    async fn create_rejects_duplicates() {
        let store = store();
        let error = service(&store)
            .create(create_request("alice", "new@example.com"))
            .await
            .unwrap_err();
        assert_eq!(code(&error), "USERNAME_ALREADY_EXISTS");
        let error = service(&store)
            .create(create_request("new", "alice@example.com"))
            .await
            .unwrap_err();
        assert_eq!(code(&error), "EMAIL_ALREADY_EXISTS");
        assert!(!store.calls().contains(&"commit".to_owned()));
    }

    #[tokio::test]
    async fn update_changes_only_given_fields() {
        let store = store();
        let updated = service(&store)
            .update(
                1,
                UpdateUserRequest {
                    username: Some("alice2".into()),
                    email: Some("alice2@example.com".into()),
                    role: Some(UserRole::Admin),
                    enabled: Some(false),
                },
            )
            .await
            .unwrap();
        assert_eq!(
            (
                updated.username.as_str(),
                updated.email.as_str(),
                updated.role,
                updated.enabled
            ),
            ("alice2", "alice2@example.com", UserRole::Admin, false)
        );
        let unchanged = service(&store).update(2, UpdateUserRequest::default()).await.unwrap();
        assert_eq!(
            (unchanged.username.as_str(), unchanged.role, unchanged.enabled),
            ("bob", UserRole::Manager, true)
        );
    }

    #[tokio::test]
    async fn update_with_same_username_or_email_skips_duplicate_check() {
        let store = store();
        let request = UpdateUserRequest {
            username: Some("alice".into()),
            email: Some("alice@example.com".into()),
            ..UpdateUserRequest::default()
        };
        service(&store).update(1, request).await.unwrap();
        assert!(!store.calls().iter().any(|c| c.starts_with("exists_by")));
    }

    #[tokio::test]
    async fn update_rejects_missing_user_and_duplicates() {
        let store = store();
        let error = service(&store)
            .update(99, UpdateUserRequest::default())
            .await
            .unwrap_err();
        assert_eq!(code(&error), "USER_NOT_FOUND");
        let taken_name = UpdateUserRequest {
            username: Some("bob".into()),
            ..UpdateUserRequest::default()
        };
        assert_eq!(
            code(&service(&store).update(1, taken_name).await.unwrap_err()),
            "USERNAME_ALREADY_EXISTS"
        );
        let taken_email = UpdateUserRequest {
            email: Some("bob@example.com".into()),
            ..UpdateUserRequest::default()
        };
        assert_eq!(
            code(&service(&store).update(1, taken_email).await.unwrap_err()),
            "EMAIL_ALREADY_EXISTS"
        );
    }

    #[tokio::test]
    async fn delete_removes_or_reports_not_found() {
        let store = store();
        service(&store).delete(1).await.unwrap();
        assert!(store.user("alice").is_none());
        assert_eq!(code(&service(&store).delete(1).await.unwrap_err()), "USER_NOT_FOUND");
    }

    #[tokio::test]
    async fn record_login_failure_increments_and_locks_at_ten() {
        let store = store();
        for _ in 0..9 {
            service(&store).record_login_failure("alice").await.unwrap();
        }
        let alice = store.user("alice").unwrap();
        assert_eq!((alice.failed_login_attempts, alice.locked_until), (9, None));

        let before = json_time::now_local();
        service(&store).record_login_failure("alice").await.unwrap();
        let alice = store.user("alice").unwrap();
        assert_eq!(alice.failed_login_attempts, 10);
        let locked_until = alice.locked_until.unwrap();
        assert!(
            locked_until >= json_time::round_to_micros(before + TimeDelta::minutes(30)) - TimeDelta::microseconds(1)
        );
        assert_eq!(locked_until, json_time::round_to_micros(locked_until));
    }

    #[tokio::test]
    async fn record_login_failure_ignores_unknown_user() {
        let store = store();
        service(&store).record_login_failure("nobody").await.unwrap();
        assert!(!store.calls().iter().any(|c| c.starts_with("increment")));
    }

    #[tokio::test]
    async fn reset_login_attempts_clears_failures_and_lock() {
        let store = store();
        for _ in 0..10 {
            service(&store).record_login_failure("alice").await.unwrap();
        }
        service(&store).reset_login_attempts("alice").await.unwrap();
        let alice = store.user("alice").unwrap();
        assert_eq!((alice.failed_login_attempts, alice.locked_until), (0, None));
    }

    /// 各 DB 操作の失敗が 500 (Internal) として伝わること
    #[tokio::test]
    async fn database_failures_become_internal_errors() {
        type Call = for<'a> fn(&'a UserServiceImpl) -> futures_like::BoxFuture<'a>;
        let cases: Vec<(&'static str, Call)> = vec![
            ("begin", |s| Box::pin(async move { s.find_all(1, 20).await.map(drop) })),
            ("find_all", |s| {
                Box::pin(async move { s.find_all(1, 20).await.map(drop) })
            }),
            ("count", |s| Box::pin(async move { s.find_all(1, 20).await.map(drop) })),
            ("commit", |s| Box::pin(async move { s.find_all(1, 20).await.map(drop) })),
            ("begin", |s| Box::pin(async move { s.find_by_id(1).await.map(drop) })),
            ("find_by_id", |s| {
                Box::pin(async move { s.find_by_id(1).await.map(drop) })
            }),
            ("commit", |s| Box::pin(async move { s.find_by_id(1).await.map(drop) })),
            ("begin", |s| {
                Box::pin(async move { s.create(create_request("c", "c@example.com")).await.map(drop) })
            }),
            ("exists_by_username", |s| {
                Box::pin(async move { s.create(create_request("c", "c@example.com")).await.map(drop) })
            }),
            ("exists_by_email", |s| {
                Box::pin(async move { s.create(create_request("c", "c@example.com")).await.map(drop) })
            }),
            ("insert", |s| {
                Box::pin(async move { s.create(create_request("c", "c@example.com")).await.map(drop) })
            }),
            ("find_by_id", |s| {
                Box::pin(async move { s.create(create_request("c", "c@example.com")).await.map(drop) })
            }),
            ("commit", |s| {
                Box::pin(async move { s.create(create_request("c", "c@example.com")).await.map(drop) })
            }),
            ("begin", |s| {
                Box::pin(async move { s.update(1, UpdateUserRequest::default()).await.map(drop) })
            }),
            ("find_by_id", |s| {
                Box::pin(async move { s.update(1, UpdateUserRequest::default()).await.map(drop) })
            }),
            ("exists_by_username", |s| {
                Box::pin(async move {
                    let r = UpdateUserRequest {
                        username: Some("x1".into()),
                        ..UpdateUserRequest::default()
                    };
                    s.update(1, r).await.map(drop)
                })
            }),
            ("exists_by_email", |s| {
                Box::pin(async move {
                    let r = UpdateUserRequest {
                        email: Some("x1@example.com".into()),
                        ..UpdateUserRequest::default()
                    };
                    s.update(1, r).await.map(drop)
                })
            }),
            ("update", |s| {
                Box::pin(async move { s.update(1, UpdateUserRequest::default()).await.map(drop) })
            }),
            ("commit", |s| {
                Box::pin(async move { s.update(1, UpdateUserRequest::default()).await.map(drop) })
            }),
            ("begin", |s| Box::pin(async move { s.delete(1).await })),
            ("find_by_id", |s| Box::pin(async move { s.delete(1).await })),
            ("delete_by_id", |s| Box::pin(async move { s.delete(1).await })),
            ("commit", |s| Box::pin(async move { s.delete(1).await })),
            ("begin", |s| {
                Box::pin(async move { s.record_login_failure("alice").await })
            }),
            ("find_by_username", |s| {
                Box::pin(async move { s.record_login_failure("alice").await })
            }),
            ("increment_failed_login_attempts", |s| {
                Box::pin(async move { s.record_login_failure("alice").await })
            }),
            ("commit", |s| {
                Box::pin(async move { s.record_login_failure("alice").await })
            }),
            ("begin", |s| {
                Box::pin(async move { s.reset_login_attempts("alice").await })
            }),
            ("reset_failed_login_attempts", |s| {
                Box::pin(async move { s.reset_login_attempts("alice").await })
            }),
            ("commit", |s| {
                Box::pin(async move { s.reset_login_attempts("alice").await })
            }),
        ];
        for (operation, call) in cases {
            let store = store();
            store.fail_on(operation);
            let error = call(&service(&store)).await.unwrap_err();
            assert_eq!(code(&error), "INTERNAL", "{operation}");
        }
    }

    #[tokio::test]
    async fn lock_failure_is_internal_error() {
        let store = store();
        for _ in 0..9 {
            service(&store).record_login_failure("alice").await.unwrap();
        }
        store.fail_on("lock_account");
        let error = service(&store).record_login_failure("alice").await.unwrap_err();
        assert_eq!(code(&error), "INTERNAL");
    }

    #[tokio::test]
    async fn row_missing_after_write_is_internal_error() {
        // INSERT / UPDATE の直後の再取得で行が見つからない (Java の orElseThrow → 500)
        let store = store();
        store.find_by_id_missing_from(1);
        let error = service(&store)
            .create(create_request("c", "c@example.com"))
            .await
            .unwrap_err();
        assert_eq!(error, AppError::internal("No value present"));

        let store2 = self::store();
        store2.find_by_id_missing_from(2);
        let error = service(&store2)
            .update(1, UpdateUserRequest::default())
            .await
            .unwrap_err();
        assert_eq!(error, AppError::internal("No value present"));
        assert_eq!(code(&AppError::Unauthorized), "OTHER");
    }

    mod futures_like {
        pub type BoxFuture<'a> =
            std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), crate::exception::AppError>> + Send + 'a>>;
    }
}
