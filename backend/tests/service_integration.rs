//! Service を PostgreSQL の Repository と組み合わせた結合テスト。

#![allow(clippy::unwrap_used, clippy::expect_used)] // テストコード

mod common;

use std::time::Duration;

use app::config::AppConfig;
use app::exception::{AppError, ErrorCode};
use app::model::dto::online_batch::StartOnlineBatchRequest;
use app::model::dto::user::{CreateUserRequest, UpdateUserRequest};
use app::model::enums::{BatchJobStatus, UserRole};
use app::state::AppState;

async fn state() -> (common::TestDb, AppState) {
    let (db, pool) = common::migrated_pool().await;
    app::db::migrate(&pool, true).await.unwrap();
    let config = AppConfig::load(|name| (name == "APP_PROFILE").then(|| "dev".to_owned()), None).unwrap();
    (db, AppState::new(config, pool))
}

#[tokio::test]
async fn user_lifecycle_and_login_after_create() {
    let (_db, state) = state().await;
    let users = state.user_service.as_ref();
    let created = users
        .create(CreateUserRequest {
            username: "carol".into(),
            email: "carol@example.com".into(),
            password: "Password1!".into(),
            role: UserRole::User,
        })
        .await
        .unwrap();
    assert!(state.auth.authenticate("carol", "Password1!").await.is_ok());

    let page = users.find_all(1, 2).await.unwrap();
    assert_eq!(
        (
            page.data.len(),
            page.pagination.total_elements,
            page.pagination.total_pages
        ),
        (2, 4, 2)
    );
    assert!(matches!(users.find_all(0, 20).await, Err(AppError::Internal(_))));

    let updated = users
        .update(
            created.id,
            UpdateUserRequest {
                role: Some(UserRole::Manager),
                enabled: Some(false),
                ..UpdateUserRequest::default()
            },
        )
        .await
        .unwrap();
    assert_eq!((updated.role, updated.enabled), (UserRole::Manager, false));
    assert!(updated.updated_at >= created.updated_at);

    // 重複はエラーになり、トランザクションは破棄される
    let duplicate = users
        .update(
            created.id,
            UpdateUserRequest {
                username: Some("admin".into()),
                ..UpdateUserRequest::default()
            },
        )
        .await;
    assert_eq!(duplicate.unwrap_err(), AppError::new(ErrorCode::UsernameAlreadyExists));
    assert_eq!(users.find_by_id(created.id).await.unwrap().username, "carol");

    users.delete(created.id).await.unwrap();
    assert_eq!(
        users.find_by_id(created.id).await.unwrap_err(),
        AppError::new(ErrorCode::UserNotFound)
    );
}

#[tokio::test]
async fn login_failures_lock_the_account() {
    let (_db, state) = state().await;
    for _ in 0..10 {
        state.user_service.record_login_failure("user1").await.unwrap();
    }
    assert!(matches!(
        state.auth.authenticate("user1", "Password1!").await,
        Err(app::security::auth::AuthError::Locked)
    ));
    state.user_service.reset_login_attempts("user1").await.unwrap();
    assert!(state.auth.authenticate("user1", "Password1!").await.is_ok());
}

#[tokio::test]
async fn online_batch_runs_against_database() {
    let (_db, state) = state().await;
    let batches = state.batch_service.as_ref();
    let started = batches
        .start(StartOnlineBatchRequest {
            job_name: "CSV取込".into(),
            total_items: 3,
            failure_at_item: None,
            processing_delay_ms: Some(0),
        })
        .await
        .unwrap();
    let mut job = batches.find_by_id(started.id).await.unwrap();
    for _ in 0..100 {
        if job.status == BatchJobStatus::Completed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        job = batches.find_by_id(started.id).await.unwrap();
    }
    assert_eq!(job.status, BatchJobStatus::Completed);
    assert_eq!(job.recent_events.len(), 8);
    // DB に保存された日時はマイクロ秒精度
    assert_eq!(job.started_at.unwrap().and_utc().timestamp_subsec_nanos() % 1_000, 0);

    let interrupted = batches
        .start(StartOnlineBatchRequest {
            job_name: "中断".into(),
            total_items: 3,
            failure_at_item: None,
            processing_delay_ms: Some(2000),
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    batches.shutdown().await;
    let job = batches.find_by_id(interrupted.id).await.unwrap();
    assert_eq!(job.status, BatchJobStatus::Failed);
    assert!(job.recent_events[0].ends_with("ジョブが中断されました"));
    assert_eq!(batches.find_all().await.unwrap().len(), 2);
}
