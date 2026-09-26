use chrono::NaiveDateTime;

use crate::model::enums::BatchJobStatus;

/// online_batch_jobs テーブルの行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineBatchJob {
    pub id: i64,
    pub job_name: String,
    pub status: BatchJobStatus,
    pub total_items: i32,
    pub processed_items: i32,
    pub success_count: i32,
    pub failure_count: i32,
    pub progress_percent: i32,
    pub failure_at_item: Option<i32>,
    pub processing_delay_ms: i32,
    pub current_item: Option<String>,
    /// 直近イベントの JSON 配列 (文字列のまま保持する)
    pub recent_events: String,
    pub created_at: NaiveDateTime,
    pub started_at: Option<NaiveDateTime>,
    pub completed_at: Option<NaiveDateTime>,
    pub updated_at: NaiveDateTime,
}

/// INSERT する値 (id・作成日時・更新日時は DB が決める)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOnlineBatchJob {
    pub job_name: String,
    pub status: BatchJobStatus,
    pub total_items: i32,
    pub processed_items: i32,
    pub success_count: i32,
    pub failure_count: i32,
    pub progress_percent: i32,
    pub failure_at_item: Option<i32>,
    pub processing_delay_ms: i32,
    pub current_item: Option<String>,
    pub recent_events: String,
    pub started_at: Option<NaiveDateTime>,
    pub completed_at: Option<NaiveDateTime>,
}
