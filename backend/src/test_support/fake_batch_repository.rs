//! メモリ上で動く OnlineBatchJobRepository の偽物。n 回目の呼び出しから失敗させることもできる。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::model::entity::{NewOnlineBatchJob, OnlineBatchJob};
use crate::repository::OnlineBatchJobRepository;
use crate::util::json_time;

#[derive(Default)]
struct Inner {
    jobs: Vec<OnlineBatchJob>,
    next_id: i64,
    calls: HashMap<&'static str, usize>,
    /// 操作名 → この回数目 (1 始まり) 以降は失敗
    fail_from: HashMap<&'static str, usize>,
    /// find_by_id がこの回数目以降は None を返す
    missing_from: Option<usize>,
}

#[derive(Clone, Default)]
pub struct FakeBatchRepository {
    inner: Arc<Mutex<Inner>>,
}

impl FakeBatchRepository {
    pub fn fail_from(&self, operation: &'static str, nth_call: usize) {
        self.inner.lock().unwrap().fail_from.insert(operation, nth_call);
    }

    pub fn missing_from(&self, nth_call: usize) {
        self.inner.lock().unwrap().missing_from = Some(nth_call);
    }

    pub fn job(&self, id: i64) -> OnlineBatchJob {
        self.inner
            .lock()
            .unwrap()
            .jobs
            .iter()
            .find(|j| j.id == id)
            .cloned()
            .unwrap()
    }

    /// 行を直接書き換える (壊れたデータの再現用)。
    pub fn modify(&self, id: i64, f: impl FnOnce(&mut OnlineBatchJob)) {
        let mut inner = self.inner.lock().unwrap();
        f(inner.jobs.iter_mut().find(|j| j.id == id).unwrap());
    }

    pub fn update_count(&self) -> usize {
        self.inner.lock().unwrap().calls.get("update").copied().unwrap_or(0)
    }

    /// 呼び出しを数え、失敗させる回数目なら Err
    fn call(&self, operation: &'static str) -> Result<usize, sqlx::Error> {
        let mut inner = self.inner.lock().unwrap();
        let count = inner.calls.entry(operation).or_insert(0);
        *count += 1;
        let count = *count;
        if inner.fail_from.get(operation).is_some_and(|&n| count >= n) {
            return Err(sqlx::Error::Protocol(format!("injected failure: {operation}")));
        }
        Ok(count)
    }
}

#[async_trait]
impl OnlineBatchJobRepository for FakeBatchRepository {
    async fn find_by_id(&self, id: i64) -> Result<Option<OnlineBatchJob>, sqlx::Error> {
        let count = self.call("find_by_id")?;
        let inner = self.inner.lock().unwrap();
        if inner.missing_from.is_some_and(|n| count >= n) {
            return Ok(None);
        }
        Ok(inner.jobs.iter().find(|j| j.id == id).cloned())
    }

    async fn find_all(&self) -> Result<Vec<OnlineBatchJob>, sqlx::Error> {
        self.call("find_all")?;
        let mut jobs = self.inner.lock().unwrap().jobs.clone();
        jobs.sort_by_key(|j| std::cmp::Reverse((j.created_at, j.id)));
        Ok(jobs)
    }

    async fn insert(&self, job: &NewOnlineBatchJob) -> Result<i64, sqlx::Error> {
        self.call("insert")?;
        let mut inner = self.inner.lock().unwrap();
        inner.next_id += 1;
        let now = json_time::round_to_micros(json_time::now_local());
        let id = inner.next_id;
        inner.jobs.push(OnlineBatchJob {
            id,
            job_name: job.job_name.clone(),
            status: job.status,
            total_items: job.total_items,
            processed_items: job.processed_items,
            success_count: job.success_count,
            failure_count: job.failure_count,
            progress_percent: job.progress_percent,
            failure_at_item: job.failure_at_item,
            processing_delay_ms: job.processing_delay_ms,
            current_item: job.current_item.clone(),
            recent_events: job.recent_events.clone(),
            created_at: now,
            started_at: job.started_at,
            completed_at: job.completed_at,
            updated_at: now,
        });
        Ok(id)
    }

    async fn update(&self, job: &OnlineBatchJob) -> Result<(), sqlx::Error> {
        self.call("update")?;
        let mut inner = self.inner.lock().unwrap();
        if let Some(existing) = inner.jobs.iter_mut().find(|j| j.id == job.id) {
            let job_name = existing.job_name.clone();
            let total_items = existing.total_items;
            *existing = job.clone();
            // update の対象外の項目は保持する
            existing.job_name = job_name;
            existing.total_items = total_items;
        }
        Ok(())
    }
}
