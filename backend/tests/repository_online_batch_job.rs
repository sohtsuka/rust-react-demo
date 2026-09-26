//! OnlineBatchJobRepository の結合テスト (Java 版 OnlineBatchJobRepositoryTest 相当 + α)。

#![allow(clippy::unwrap_used, clippy::expect_used)] // テストコード

mod common;

use app::model::entity::NewOnlineBatchJob;
use app::model::enums::BatchJobStatus;
use app::repository::{OnlineBatchJobRepository, PgOnlineBatchJobRepository};
use chrono::NaiveDate;

fn new_job(job_name: &str) -> NewOnlineBatchJob {
    NewOnlineBatchJob {
        job_name: job_name.into(),
        status: BatchJobStatus::Accepted,
        total_items: 5,
        processed_items: 0,
        success_count: 0,
        failure_count: 0,
        progress_percent: 0,
        failure_at_item: Some(3),
        processing_delay_ms: 400,
        current_item: None,
        recent_events: r#"["2026-04-25T10:00 ジョブを受け付けました"]"#.into(),
        started_at: None,
        completed_at: None,
    }
}

#[tokio::test]
async fn insert_and_find_by_id() {
    let (_db, pool) = common::migrated_pool().await;
    let repo = PgOnlineBatchJobRepository::new(pool);
    let id = repo.insert(&new_job("CSV取込")).await.unwrap();
    let found = repo.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(found.id, id);
    assert_eq!(found.job_name, "CSV取込");
    assert_eq!(found.status, BatchJobStatus::Accepted);
    assert_eq!(found.total_items, 5);
    assert_eq!(found.failure_at_item, Some(3));
    assert_eq!(found.processing_delay_ms, 400);
    assert_eq!(found.current_item, None);
    assert_eq!(found.recent_events, r#"["2026-04-25T10:00 ジョブを受け付けました"]"#);
    assert_eq!(found.started_at, None);
    assert_eq!(found.completed_at, None);
    assert_eq!(repo.find_by_id(id + 1).await.unwrap(), None);
}

#[tokio::test]
async fn update_changes_progress_fields_only() {
    let (_db, pool) = common::migrated_pool().await;
    let repo = PgOnlineBatchJobRepository::new(pool);
    let id = repo.insert(&new_job("進捗更新")).await.unwrap();
    let mut job = repo.find_by_id(id).await.unwrap().unwrap();
    let at = NaiveDate::from_ymd_opt(2026, 4, 25)
        .unwrap()
        .and_hms_micro_opt(10, 0, 1, 500_000)
        .unwrap();
    job.status = BatchJobStatus::Running;
    job.processed_items = 2;
    job.success_count = 2;
    job.failure_count = 1;
    job.progress_percent = 40;
    job.current_item = Some("データ3/5".into());
    job.recent_events = "[]".into();
    job.started_at = Some(at);
    job.completed_at = Some(at);
    // 以下は update の対象外
    job.job_name = "changed".into();
    job.total_items = 99;
    repo.update(&job).await.unwrap();

    let found = repo.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(found.status, BatchJobStatus::Running);
    assert_eq!(found.processed_items, 2);
    assert_eq!(found.success_count, 2);
    assert_eq!(found.failure_count, 1);
    assert_eq!(found.progress_percent, 40);
    assert_eq!(found.current_item.as_deref(), Some("データ3/5"));
    assert_eq!(found.recent_events, "[]");
    assert_eq!(found.started_at, Some(at));
    assert_eq!(found.completed_at, Some(at));
    assert_eq!(found.job_name, "進捗更新");
    assert_eq!(found.total_items, 5);
    assert!(found.updated_at >= found.created_at);
}

#[tokio::test]
async fn find_all_returns_newest_first() {
    let (_db, pool) = common::migrated_pool().await;
    let repo = PgOnlineBatchJobRepository::new(pool.clone());
    assert!(repo.find_all().await.unwrap().is_empty());
    let first = repo.insert(&new_job("先行ジョブ")).await.unwrap();
    let second = repo.insert(&new_job("後続ジョブ")).await.unwrap();
    let third = repo.insert(&new_job("同時刻ジョブ")).await.unwrap();
    // second と third を同じ作成日時にして、id の降順になることも確かめる
    sqlx::query("UPDATE online_batch_jobs SET created_at = (SELECT created_at FROM online_batch_jobs WHERE id = $1) WHERE id = $2")
        .bind(second)
        .bind(third)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE online_batch_jobs SET created_at = created_at - INTERVAL '1 second' WHERE id = $1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();

    let ids: Vec<i64> = repo.find_all().await.unwrap().into_iter().map(|j| j.id).collect();
    assert_eq!(ids, [third, second, first]);
}

#[tokio::test]
async fn unknown_status_in_database_is_a_decode_error() {
    let (_db, pool) = common::migrated_pool().await;
    let repo = PgOnlineBatchJobRepository::new(pool.clone());
    let id = repo.insert(&new_job("壊れたジョブ")).await.unwrap();
    sqlx::query("UPDATE online_batch_jobs SET status = 'DONE' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let error = repo.find_by_id(id).await.unwrap_err();
    assert!(
        error.to_string().contains("No enum constant BatchJobStatus.DONE"),
        "{error}"
    );
}
