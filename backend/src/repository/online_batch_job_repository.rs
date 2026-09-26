use async_trait::async_trait;
use sqlx::PgPool;

use crate::model::entity::{NewOnlineBatchJob, OnlineBatchJob};
use crate::model::enums::BatchJobStatus;

/// online_batch_jobs テーブルへのアクセス (Java 版 `OnlineBatchJobRepository` Mapper 相当)。
/// Java 版の OnlineBatchServiceImpl はトランザクションを使わないため、1 文ずつ自動コミットする。
#[async_trait]
pub trait OnlineBatchJobRepository: Send + Sync {
    async fn find_by_id(&self, id: i64) -> Result<Option<OnlineBatchJob>, sqlx::Error>;
    /// 作成日時の新しい順 (同時刻なら id の大きい順)
    async fn find_all(&self) -> Result<Vec<OnlineBatchJob>, sqlx::Error>;
    /// 作成したジョブの id を返す
    async fn insert(&self, job: &NewOnlineBatchJob) -> Result<i64, sqlx::Error>;
    /// 進捗に関する項目を更新する (ジョブ名・件数などの設定値は更新しない)
    async fn update(&self, job: &OnlineBatchJob) -> Result<(), sqlx::Error>;
}

pub struct PgOnlineBatchJobRepository {
    pool: PgPool,
}

impl PgOnlineBatchJobRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl OnlineBatchJobRepository for PgOnlineBatchJobRepository {
    async fn find_by_id(&self, id: i64) -> Result<Option<OnlineBatchJob>, sqlx::Error> {
        sqlx::query_as!(
            OnlineBatchJob,
            r#"SELECT id, job_name, status AS "status: BatchJobStatus", total_items, processed_items,
                      success_count, failure_count, progress_percent, failure_at_item, processing_delay_ms,
                      current_item, recent_events, created_at, started_at, completed_at, updated_at
               FROM online_batch_jobs
               WHERE id = $1"#,
            id
        )
        .fetch_optional(&self.pool)
        .await
    }

    async fn find_all(&self) -> Result<Vec<OnlineBatchJob>, sqlx::Error> {
        sqlx::query_as!(
            OnlineBatchJob,
            r#"SELECT id, job_name, status AS "status: BatchJobStatus", total_items, processed_items,
                      success_count, failure_count, progress_percent, failure_at_item, processing_delay_ms,
                      current_item, recent_events, created_at, started_at, completed_at, updated_at
               FROM online_batch_jobs
               ORDER BY created_at DESC, id DESC"#
        )
        .fetch_all(&self.pool)
        .await
    }

    async fn insert(&self, job: &NewOnlineBatchJob) -> Result<i64, sqlx::Error> {
        sqlx::query_scalar!(
            r#"INSERT INTO online_batch_jobs (
                   job_name, status, total_items, processed_items, success_count, failure_count,
                   progress_percent, failure_at_item, processing_delay_ms, current_item, recent_events,
                   created_at, started_at, completed_at, updated_at
               )
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, CURRENT_TIMESTAMP, $12, $13, CURRENT_TIMESTAMP)
               RETURNING id"#,
            job.job_name,
            job.status.as_str(),
            job.total_items,
            job.processed_items,
            job.success_count,
            job.failure_count,
            job.progress_percent,
            job.failure_at_item,
            job.processing_delay_ms,
            job.current_item,
            job.recent_events,
            job.started_at,
            job.completed_at
        )
        .fetch_one(&self.pool)
        .await
    }

    async fn update(&self, job: &OnlineBatchJob) -> Result<(), sqlx::Error> {
        sqlx::query!(
            r#"UPDATE online_batch_jobs
               SET status           = $1,
                   processed_items  = $2,
                   success_count    = $3,
                   failure_count    = $4,
                   progress_percent = $5,
                   current_item     = $6,
                   recent_events    = $7,
                   started_at       = $8,
                   completed_at     = $9,
                   updated_at       = CURRENT_TIMESTAMP
               WHERE id = $10"#,
            job.status.as_str(),
            job.processed_items,
            job.success_count,
            job.failure_count,
            job.progress_percent,
            job.current_item,
            job.recent_events,
            job.started_at,
            job.completed_at,
            job.id
        )
        .execute(&self.pool)
        .await
        .map(drop)
    }
}
