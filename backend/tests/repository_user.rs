//! UserRepository (PgUserStore) の結合テスト (Java 版 UserRepositoryTest 相当 + α)。

#![allow(clippy::unwrap_used, clippy::expect_used)] // テストコード

mod common;

use app::model::entity::NewUser;
use app::model::enums::UserRole;
use app::repository::{PgUserStore, UserRepository, UserStore};
use chrono::NaiveDate;

fn new_user(username: &str, email: &str) -> NewUser {
    NewUser {
        username: username.into(),
        email: email.into(),
        password: "salt:hash".into(),
        role: UserRole::User,
        enabled: true,
        failed_login_attempts: 0,
    }
}

/// ユーザーを作成してコミットし、id を返す。
async fn create(store: &PgUserStore, username: &str) -> i64 {
    let mut repo = store.begin().await.unwrap();
    let id = repo
        .insert(&new_user(username, &format!("{username}@example.com")))
        .await
        .unwrap();
    repo.commit().await.unwrap();
    id
}

async fn begin(store: &PgUserStore) -> Box<dyn UserRepository> {
    store.begin().await.unwrap()
}

#[tokio::test]
async fn insert_and_find_by_id() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    let mut repo = begin(&store).await;
    let id = repo.insert(&new_user("alice", "alice@example.com")).await.unwrap();
    let found = repo.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(found.id, id);
    assert_eq!(found.username, "alice");
    assert_eq!(found.email, "alice@example.com");
    assert_eq!(found.password, "salt:hash");
    assert_eq!(found.role, UserRole::User);
    assert!(found.enabled);
    assert_eq!(found.failed_login_attempts, 0);
    assert_eq!(found.locked_until, None);
    assert_eq!(found.created_at, found.updated_at);
    assert_eq!(repo.find_by_id(id + 1).await.unwrap(), None);
}

#[tokio::test]
async fn find_by_username_and_email() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    create(&store, "bob").await;
    let mut repo = begin(&store).await;
    assert_eq!(
        repo.find_by_username("bob").await.unwrap().unwrap().email,
        "bob@example.com"
    );
    assert_eq!(repo.find_by_username("notexist").await.unwrap(), None);
    assert_eq!(
        repo.find_by_email("bob@example.com").await.unwrap().unwrap().username,
        "bob"
    );
    assert_eq!(repo.find_by_email("other@example.com").await.unwrap(), None);
}

#[tokio::test]
async fn exists_by_username_and_email() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    create(&store, "charlie").await;
    let mut repo = begin(&store).await;
    assert!(repo.exists_by_username("charlie").await.unwrap());
    assert!(!repo.exists_by_username("notexist").await.unwrap());
    assert!(repo.exists_by_email("charlie@example.com").await.unwrap());
    assert!(!repo.exists_by_email("other@example.com").await.unwrap());
}

#[tokio::test]
async fn find_all_pages_in_id_order_and_count() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    for name in ["u1", "u2", "u3"] {
        create(&store, name).await;
    }
    let mut repo = begin(&store).await;
    let names = |users: Vec<app::model::entity::User>| users.into_iter().map(|u| u.username).collect::<Vec<_>>();
    assert_eq!(names(repo.find_all(0, 2).await.unwrap()), ["u1", "u2"]);
    assert_eq!(names(repo.find_all(2, 2).await.unwrap()), ["u3"]);
    assert!(repo.find_all(0, 0).await.unwrap().is_empty());
    assert_eq!(repo.count().await.unwrap(), 3);
}

#[tokio::test]
async fn find_all_rejects_negative_offset_or_limit() {
    // Java 版と同じく PostgreSQL のエラーになる (page=0 や負の size で 500 になる挙動の元)
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    assert!(begin(&store).await.find_all(-20, 20).await.is_err());
    assert!(begin(&store).await.find_all(0, -1).await.is_err());
}

#[tokio::test]
async fn update_changes_username_email_role_and_enabled() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    let id = create(&store, "before").await;
    let mut repo = begin(&store).await;
    let mut user = repo.find_by_id(id).await.unwrap().unwrap();
    user.username = "updated".into();
    user.email = "updated@example.com".into();
    user.role = UserRole::Manager;
    user.enabled = false;
    // 以下は update の対象外
    user.password = "changed".into();
    user.failed_login_attempts = 5;
    repo.update(&user).await.unwrap();

    let found = repo.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(found.username, "updated");
    assert_eq!(found.email, "updated@example.com");
    assert_eq!(found.role, UserRole::Manager);
    assert!(!found.enabled);
    assert_eq!(found.password, "salt:hash");
    assert_eq!(found.failed_login_attempts, 0);

    // 存在しない id の更新はエラーにならない (MyBatis と同様に 0 件更新)
    user.id = id + 100;
    repo.update(&user).await.unwrap();
}

#[tokio::test]
async fn delete_by_id_removes_user() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    let id = create(&store, "deleteme").await;
    let mut repo = begin(&store).await;
    repo.delete_by_id(id).await.unwrap();
    assert_eq!(repo.find_by_id(id).await.unwrap(), None);
}

#[tokio::test]
async fn failed_login_attempts_lock_and_reset() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    let id = create(&store, "eve").await;
    let mut repo = begin(&store).await;
    repo.increment_failed_login_attempts("eve").await.unwrap();
    repo.increment_failed_login_attempts("eve").await.unwrap();
    assert_eq!(repo.find_by_id(id).await.unwrap().unwrap().failed_login_attempts, 2);

    let locked_until = NaiveDate::from_ymd_opt(2026, 9, 26)
        .unwrap()
        .and_hms_micro_opt(12, 34, 56, 789_012)
        .unwrap();
    repo.lock_account("eve", locked_until).await.unwrap();
    assert_eq!(
        repo.find_by_id(id).await.unwrap().unwrap().locked_until,
        Some(locked_until)
    );

    repo.reset_failed_login_attempts("eve").await.unwrap();
    let found = repo.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(found.failed_login_attempts, 0);
    assert_eq!(found.locked_until, None);
}

#[tokio::test]
async fn changes_are_rolled_back_without_commit() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    {
        let mut repo = begin(&store).await;
        repo.insert(&new_user("temp", "temp@example.com")).await.unwrap();
        // commit せずに破棄
    }
    assert!(!begin(&store).await.exists_by_username("temp").await.unwrap());
    create(&store, "kept").await;
    assert!(begin(&store).await.exists_by_username("kept").await.unwrap());
}

#[tokio::test]
async fn duplicate_username_violates_unique_constraint() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool);
    create(&store, "dup").await;
    let mut repo = begin(&store).await;
    assert!(repo.insert(&new_user("dup", "other@example.com")).await.is_err());
}

#[tokio::test]
async fn unknown_role_in_database_is_a_decode_error() {
    let (_db, pool) = common::migrated_pool().await;
    let store = PgUserStore::new(pool.clone());
    let id = create(&store, "strange").await;
    sqlx::query("UPDATE users SET role = 'GUEST' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let error = begin(&store).await.find_by_id(id).await.unwrap_err();
    assert!(error.to_string().contains("No enum constant UserRole.GUEST"), "{error}");
}

#[tokio::test]
async fn begin_fails_when_pool_is_closed() {
    let (_db, pool) = common::migrated_pool().await;
    pool.close().await;
    assert!(PgUserStore::new(pool).begin().await.is_err());
}

#[tokio::test]
async fn dev_testdata_users_are_readable() {
    let (_db, pool) = common::migrated_pool().await;
    app::db::migrate(&pool, true).await.unwrap();
    let store = PgUserStore::new(pool);
    let admin = begin(&store).await.find_by_username("admin").await.unwrap().unwrap();
    assert_eq!(admin.role, UserRole::Admin);
    assert_eq!(admin.email, "admin@example.com");
    assert!(admin.password.contains(":$argon2id$"));
}

#[tokio::test]
async fn enum_columns_reject_null() {
    // NOT NULL 列なので通常は起きないが、文字列として読めない値はデコードエラーになる
    let (_db, pool) = common::migrated_pool().await;
    let role = sqlx::query_scalar::<_, UserRole>("SELECT NULL::varchar")
        .fetch_one(&pool)
        .await;
    assert!(role.is_err());
    let status = sqlx::query_scalar::<_, app::model::enums::BatchJobStatus>("SELECT NULL::varchar")
        .fetch_one(&pool)
        .await;
    assert!(status.is_err());
}
