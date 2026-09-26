use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::exception::{AppError, ErrorCode};
use crate::model::dto::online_batch::{OnlineBatchJobResponse, StartOnlineBatchRequest};
use crate::model::entity::{NewOnlineBatchJob, OnlineBatchJob};
use crate::model::enums::BatchJobStatus;
use crate::repository::OnlineBatchJobRepository;
use crate::util::json_time;
use crate::util::validation::rules::is_java_blank;

const DEFAULT_DELAY_MS: i32 = 400;
const MAX_RECENT_EVENTS: usize = 8;

/// オンラインバッチ (Java 版 `OnlineBatchService`)。
#[async_trait]
pub trait OnlineBatchService: Send + Sync {
    /// ジョブを受け付け、非同期に処理を始める。
    async fn start(&self, request: StartOnlineBatchRequest) -> Result<OnlineBatchJobResponse, AppError>;
    async fn find_all(&self) -> Result<Vec<OnlineBatchJobResponse>, AppError>;
    async fn find_by_id(&self, id: i64) -> Result<OnlineBatchJobResponse, AppError>;
    /// 実行中のジョブを中断し、その記録 (「ジョブが中断されました」) が終わるまで待つ
    /// (Java 版の `@PreDestroy shutdownNow()` 相当)。
    async fn shutdown(&self);
}

/// Java 版 `OnlineBatchServiceImpl`。1 プロセス内でジョブごとにタスクを起動し、状態は DB に記録する。
/// Java 版と同じくトランザクションは使わない。
pub struct OnlineBatchServiceImpl {
    repo: Arc<dyn OnlineBatchJobRepository>,
    tasks: TaskTracker,
    cancel: CancellationToken,
}

impl OnlineBatchServiceImpl {
    pub fn new(repo: Arc<dyn OnlineBatchJobRepository>) -> Self {
        Self {
            repo,
            tasks: TaskTracker::new(),
            cancel: CancellationToken::new(),
        }
    }
}

#[async_trait]
impl OnlineBatchService for OnlineBatchServiceImpl {
    async fn start(&self, request: StartOnlineBatchRequest) -> Result<OnlineBatchJobResponse, AppError> {
        if request.failure_at_item.is_some_and(|item| item > request.total_items) {
            return Err(AppError::with_message(
                ErrorCode::ValidationError,
                "失敗させる件番は処理件数以下で指定してください",
            ));
        }
        let id = self
            .repo
            .insert(&NewOnlineBatchJob {
                job_name: request.job_name,
                status: BatchJobStatus::Accepted,
                total_items: request.total_items,
                processed_items: 0,
                success_count: 0,
                failure_count: 0,
                progress_percent: 0,
                failure_at_item: request.failure_at_item,
                processing_delay_ms: request.processing_delay_ms.unwrap_or(DEFAULT_DELAY_MS),
                current_item: None,
                recent_events: to_json(&[event_message("ジョブを受け付けました")]),
                started_at: None,
                completed_at: None,
            })
            .await?;

        let processor = Processor {
            repo: Arc::clone(&self.repo),
            cancel: self.cancel.clone(),
        };
        self.tasks.spawn(async move {
            // Java 版は非同期処理の例外を誰も受け取らない (Future を見ていない)。ここではログにだけ残す
            if let Err(error) = processor.process(id).await {
                let message = format!("オンラインバッチ {id} の処理に失敗しました: {error}");
                tracing::error!("{message}");
            }
        });
        self.find_by_id(id).await
    }

    async fn find_all(&self) -> Result<Vec<OnlineBatchJobResponse>, AppError> {
        self.repo.find_all().await?.into_iter().map(to_response).collect()
    }

    async fn find_by_id(&self, id: i64) -> Result<OnlineBatchJobResponse, AppError> {
        to_response(get_job(self.repo.as_ref(), id).await?)
    }

    async fn shutdown(&self) {
        self.cancel.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }
}

/// 1 つのジョブを処理する (Java 版 `process` とそこから呼ばれる mark* メソッド)。
struct Processor {
    repo: Arc<dyn OnlineBatchJobRepository>,
    cancel: CancellationToken,
}

enum Outcome {
    Finished,
    Interrupted,
}

impl Processor {
    async fn process(&self, job_id: i64) -> Result<(), AppError> {
        let mut job = get_job(self.repo.as_ref(), job_id).await?;
        self.mark_running(&mut job).await?;
        let outcome = self.process_items(job_id, job.total_items).await?;
        if let Outcome::Interrupted = outcome {
            let mut job = get_job(self.repo.as_ref(), job_id).await?;
            self.mark_interrupted(&mut job).await?;
        }
        Ok(())
    }

    async fn process_items(&self, job_id: i64, total_items: i32) -> Result<Outcome, AppError> {
        for item_no in 1..=total_items {
            let mut job = get_job(self.repo.as_ref(), job_id).await?;
            self.start_item(&mut job, item_no).await?;
            if !self.sleep(job.processing_delay_ms).await {
                return Ok(Outcome::Interrupted);
            }

            let mut job = get_job(self.repo.as_ref(), job_id).await?;
            if job.failure_at_item == Some(item_no) {
                self.mark_failed(&mut job, item_no).await?;
                return Ok(Outcome::Finished);
            }
            self.mark_item_completed(&mut job, item_no).await?;
        }
        let mut job = get_job(self.repo.as_ref(), job_id).await?;
        self.mark_completed(&mut job).await?;
        Ok(Outcome::Finished)
    }

    /// 処理間隔だけ待つ。待機中に中断されたら false (Java 版の `Thread.sleep` への割り込み)。
    /// 0 以下なら待たない (中断も検出しない)。
    async fn sleep(&self, millis: i32) -> bool {
        let Ok(millis) = u64::try_from(millis) else {
            return true;
        };
        if millis == 0 {
            return true;
        }
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(millis)) => true,
            () = self.cancel.cancelled() => false,
        }
    }

    async fn save(&self, job: &mut OnlineBatchJob, message: &str) -> Result<(), AppError> {
        prepend_event(job, message)?;
        self.repo.update(job).await?;
        Ok(())
    }

    async fn mark_running(&self, job: &mut OnlineBatchJob) -> Result<(), AppError> {
        job.status = BatchJobStatus::Running;
        job.started_at = Some(json_time::round_to_micros(json_time::now_local()));
        self.save(job, "オンラインバッチを開始しました").await
    }

    async fn start_item(&self, job: &mut OnlineBatchJob, item_no: i32) -> Result<(), AppError> {
        let label = item_label(item_no, job.total_items);
        job.current_item = Some(label.clone());
        self.save(job, &format!("{label} の処理を開始しました")).await
    }

    async fn mark_item_completed(&self, job: &mut OnlineBatchJob, item_no: i32) -> Result<(), AppError> {
        let label = item_label(item_no, job.total_items);
        job.processed_items = item_no;
        job.success_count += 1;
        job.progress_percent = progress_percent(item_no, job.total_items);
        job.current_item = Some(label.clone());
        self.save(job, &format!("{label} の処理が完了しました")).await
    }

    async fn mark_failed(&self, job: &mut OnlineBatchJob, item_no: i32) -> Result<(), AppError> {
        let label = item_label(item_no, job.total_items);
        job.processed_items = item_no;
        job.failure_count = 1;
        job.progress_percent = progress_percent(item_no, job.total_items);
        job.status = BatchJobStatus::Failed;
        job.current_item = Some(label.clone());
        job.completed_at = Some(json_time::round_to_micros(json_time::now_local()));
        self.save(job, &format!("{label} でエラーが発生し、ジョブを停止しました"))
            .await
    }

    async fn mark_completed(&self, job: &mut OnlineBatchJob) -> Result<(), AppError> {
        job.status = BatchJobStatus::Completed;
        job.current_item = None;
        job.completed_at = Some(json_time::round_to_micros(json_time::now_local()));
        self.save(job, "すべてのデータを処理しました").await
    }

    async fn mark_interrupted(&self, job: &mut OnlineBatchJob) -> Result<(), AppError> {
        job.status = BatchJobStatus::Failed;
        job.completed_at = Some(json_time::round_to_micros(json_time::now_local()));
        self.save(job, "ジョブが中断されました").await
    }
}

async fn get_job(repo: &dyn OnlineBatchJobRepository, id: i64) -> Result<OnlineBatchJob, AppError> {
    repo.find_by_id(id)
        .await?
        .ok_or_else(|| AppError::new(ErrorCode::BatchJobNotFound))
}

/// 直近イベントの先頭に追加し、最大 8 件に切り詰める。
fn prepend_event(job: &mut OnlineBatchJob, message: &str) -> Result<(), AppError> {
    let mut events = parse_events(&job.recent_events)?;
    events.insert(0, event_message(message));
    events.truncate(MAX_RECENT_EVENTS);
    job.recent_events = to_json(&events);
    Ok(())
}

/// recent_events 列 (JSON 配列の文字列) を読む。null 相当 (空白だけ) は空とみなす。
fn parse_events(json: &str) -> Result<Vec<String>, AppError> {
    if is_java_blank(json) {
        return Ok(Vec::new());
    }
    serde_json::from_str(json).map_err(AppError::internal)
}

fn to_json(events: &[String]) -> String {
    serde_json::Value::from(events).to_string()
}

fn to_response(job: OnlineBatchJob) -> Result<OnlineBatchJobResponse, AppError> {
    let recent_events = parse_events(&job.recent_events)?;
    Ok(OnlineBatchJobResponse {
        id: job.id,
        job_name: job.job_name,
        status: job.status,
        total_items: job.total_items,
        processed_items: job.processed_items,
        success_count: job.success_count,
        failure_count: job.failure_count,
        progress_percent: job.progress_percent,
        failure_at_item: job.failure_at_item,
        processing_delay_ms: job.processing_delay_ms,
        current_item: job.current_item,
        created_at: job.created_at,
        started_at: job.started_at,
        completed_at: job.completed_at,
        recent_events,
    })
}

fn progress_percent(processed_items: i32, total_items: i32) -> i32 {
    if total_items == 0 {
        0
    } else {
        processed_items * 100 / total_items
    }
}

fn item_label(item_no: i32, total_items: i32) -> String {
    format!("データ{item_no}/{total_items}")
}

/// `LocalDateTime.now() + " " + message` (ナノ秒まで出る)。
fn event_message(message: &str) -> String {
    format!(
        "{} {message}",
        json_time::format_local_date_time(&json_time::now_local())
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::fake_batch_repository::FakeBatchRepository;

    fn service(repo: &FakeBatchRepository) -> OnlineBatchServiceImpl {
        OnlineBatchServiceImpl::new(Arc::new(repo.clone()))
    }

    fn request(total: i32, failure_at: Option<i32>, delay: Option<i32>) -> StartOnlineBatchRequest {
        StartOnlineBatchRequest {
            job_name: "売上CSV取込デモ".into(),
            total_items: total,
            failure_at_item: failure_at,
            processing_delay_ms: delay,
        }
    }

    /// 起動したタスクが最後まで進むよう、(止めた) 時間を十分に進める
    async fn run_to_end() {
        tokio::time::sleep(Duration::from_secs(600)).await;
    }

    fn assert_internal<T: std::fmt::Debug>(result: Result<T, AppError>) {
        let error = result.unwrap_err();
        assert_eq!(
            std::mem::discriminant(&error),
            std::mem::discriminant(&AppError::Internal(String::new())),
            "{error:?}"
        );
    }

    fn event_texts(events: &[String]) -> Vec<String> {
        // 先頭の日時 (ナノ秒まで) を取り除いてメッセージだけにする
        events.iter().map(|e| e.split_once(' ').unwrap().1.to_owned()).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn start_accepts_and_processes_to_completion() {
        let repo = FakeBatchRepository::default();
        let service = service(&repo);
        let accepted = service.start(request(3, None, Some(400))).await.unwrap();
        assert_eq!(accepted.status, BatchJobStatus::Accepted);
        assert_eq!(accepted.processing_delay_ms, 400);
        assert_eq!(event_texts(&accepted.recent_events), ["ジョブを受け付けました"]);
        assert!(accepted.recent_events[0].starts_with(&json_time::now_local().format("%Y-%m-%dT").to_string()));

        run_to_end().await;
        let done = service.find_by_id(accepted.id).await.unwrap();
        assert_eq!(done.status, BatchJobStatus::Completed);
        assert_eq!(
            (
                done.processed_items,
                done.success_count,
                done.failure_count,
                done.progress_percent
            ),
            (3, 3, 0, 100)
        );
        assert_eq!(done.current_item, None);
        assert!(done.started_at.is_some() && done.completed_at.is_some());
        assert_eq!(
            event_texts(&done.recent_events),
            [
                "すべてのデータを処理しました",
                "データ3/3 の処理が完了しました",
                "データ3/3 の処理を開始しました",
                "データ2/3 の処理が完了しました",
                "データ2/3 の処理を開始しました",
                "データ1/3 の処理が完了しました",
                "データ1/3 の処理を開始しました",
                "オンラインバッチを開始しました",
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn progress_is_integer_percentage() {
        let repo = FakeBatchRepository::default();
        let service = service(&repo);
        let id = service.start(request(8, Some(3), Some(10))).await.unwrap().id;
        run_to_end().await;
        let failed = service.find_by_id(id).await.unwrap();
        // 3 * 100 / 8 = 37
        assert_eq!(failed.progress_percent, 37);
    }

    #[tokio::test(start_paused = true)]
    async fn fails_at_requested_item() {
        let repo = FakeBatchRepository::default();
        let service = service(&repo);
        let id = service.start(request(5, Some(2), None)).await.unwrap().id;
        run_to_end().await;
        let failed = service.find_by_id(id).await.unwrap();
        assert_eq!(failed.status, BatchJobStatus::Failed);
        assert_eq!(
            (
                failed.processed_items,
                failed.success_count,
                failed.failure_count,
                failed.progress_percent
            ),
            (2, 1, 1, 40)
        );
        assert_eq!(failed.current_item.as_deref(), Some("データ2/5"));
        assert!(failed.completed_at.is_some());
        assert_eq!(
            event_texts(&failed.recent_events)[0],
            "データ2/5 でエラーが発生し、ジョブを停止しました"
        );
        // 処理間隔の既定値
        assert_eq!(failed.processing_delay_ms, DEFAULT_DELAY_MS);
    }

    #[tokio::test(start_paused = true)]
    async fn rejects_failure_item_beyond_total() {
        let repo = FakeBatchRepository::default();
        let error = service(&repo).start(request(3, Some(4), None)).await.unwrap_err();
        assert_eq!(
            error,
            AppError::with_message(
                ErrorCode::ValidationError,
                "失敗させる件番は処理件数以下で指定してください"
            )
        );
        assert!(service(&repo).find_all().await.unwrap().is_empty());
        // 同じ値は可
        assert!(service(&repo).start(request(3, Some(3), Some(0))).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn recent_events_keep_latest_eight() {
        let repo = FakeBatchRepository::default();
        let service = service(&repo);
        let id = service.start(request(10, None, Some(0))).await.unwrap().id;
        run_to_end().await;
        let done = service.find_by_id(id).await.unwrap();
        assert_eq!(done.recent_events.len(), 8);
        assert_eq!(event_texts(&done.recent_events)[7], "データ7/10 の処理が完了しました");
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_interrupts_sleeping_job_and_waits_for_record() {
        let repo = FakeBatchRepository::default();
        let service = service(&repo);
        let id = service.start(request(3, None, Some(2000))).await.unwrap().id;
        tokio::time::sleep(Duration::from_millis(100)).await;
        service.shutdown().await;
        let job = repo.job(id);
        assert_eq!(job.status, BatchJobStatus::Failed);
        assert!(job.completed_at.is_some());
        assert_eq!(job.current_item.as_deref(), Some("データ1/3"));
        let events = event_texts(&serde_json::from_str::<Vec<String>>(&job.recent_events).unwrap());
        assert_eq!(events[0], "ジョブが中断されました");
    }

    #[tokio::test(start_paused = true)]
    async fn zero_or_negative_delay_does_not_wait_or_notice_cancellation() {
        let repo = FakeBatchRepository::default();
        let service = service(&repo);
        let zero = service.start(request(2, None, Some(0))).await.unwrap().id;
        let negative = service.start(request(2, None, Some(-5))).await.unwrap().id;
        service.shutdown().await;
        assert_eq!(repo.job(zero).status, BatchJobStatus::Completed);
        assert_eq!(repo.job(negative).status, BatchJobStatus::Completed);
    }

    #[tokio::test(start_paused = true)]
    async fn find_all_returns_newest_first_and_find_by_id_reports_missing() {
        let repo = FakeBatchRepository::default();
        let service = service(&repo);
        let first = service.start(request(1, None, Some(0))).await.unwrap().id;
        let second = service.start(request(1, None, Some(0))).await.unwrap().id;
        let ids: Vec<i64> = service.find_all().await.unwrap().iter().map(|j| j.id).collect();
        assert_eq!(ids, [second, first]);
        assert_eq!(
            service.find_by_id(99).await.unwrap_err(),
            AppError::new(ErrorCode::BatchJobNotFound)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn repository_failures_in_requests_are_internal_errors() {
        let repo = FakeBatchRepository::default();
        repo.fail_from("insert", 1);
        assert_internal(service(&repo).start(request(1, None, None)).await);
        let repo = FakeBatchRepository::default();
        repo.fail_from("find_all", 1);
        assert_internal(service(&repo).find_all().await);
    }

    #[tokio::test(start_paused = true)]
    async fn broken_recent_events_are_internal_errors() {
        let repo = FakeBatchRepository::default();
        let service = service(&repo);
        let id = service.start(request(1, None, Some(0))).await.unwrap().id;
        repo.modify(id, |job| job.recent_events = "not json".into());
        assert_internal(service.find_by_id(id).await);
        assert_internal(service.find_all().await);
        run_to_end().await;
        // 処理側も最初のイベント追加で失敗し、更新されない
        assert_eq!(repo.update_count(), 0);
        repo.modify(id, |job| job.recent_events = " ".into());
        assert!(service.find_by_id(id).await.unwrap().recent_events.is_empty());
    }

    /// 処理の各段階で DB エラーやジョブの消失が起きると、そこで処理が止まる (ログにだけ残る)
    #[tokio::test(start_paused = true)]
    async fn processing_stops_at_repository_failures() {
        // find_by_id の呼び出し順: 1 = start の応答, 2 = 処理開始, 3 = 1 件目の開始, 4 = 待機後, 5 = 完了/中断
        for (nth, expected_updates) in [(2, 0), (3, 1), (4, 2), (5, 3)] {
            for missing in [false, true] {
                let _guard = tracing::subscriber::set_default(tracing_subscriber::fmt().with_test_writer().finish());
                let repo = FakeBatchRepository::default();
                if missing {
                    repo.missing_from(nth);
                } else {
                    repo.fail_from("find_by_id", nth);
                }
                let service = service(&repo);
                service.start(request(1, None, Some(10))).await.unwrap();
                run_to_end().await;
                assert_eq!(repo.update_count(), expected_updates, "nth={nth} missing={missing}");
            }
        }
        // update の呼び出し順: 1 = 開始, 2 = 1 件目の開始, 3 = 1 件目の完了 / 失敗, 4 = 全件完了
        for (failure_at, nth) in [(None, 1), (None, 2), (None, 3), (None, 4), (Some(1), 3)] {
            let repo = FakeBatchRepository::default();
            repo.fail_from("update", nth);
            let service = service(&repo);
            let id = service.start(request(1, failure_at, Some(10))).await.unwrap().id;
            run_to_end().await;
            assert_ne!(repo.job(id).status, BatchJobStatus::Completed);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn interrupted_record_failures_stop_processing() {
        for (nth_find, nth_update) in [(4, 0), (0, 3)] {
            let repo = FakeBatchRepository::default();
            if nth_find > 0 {
                repo.missing_from(nth_find);
            } else {
                repo.fail_from("update", nth_update);
            }
            let service = service(&repo);
            let id = service.start(request(3, None, Some(2000))).await.unwrap().id;
            tokio::time::sleep(Duration::from_millis(100)).await;
            service.shutdown().await;
            assert_eq!(repo.job(id).status, BatchJobStatus::Running);
        }
    }

    #[test]
    fn helpers() {
        assert_eq!(progress_percent(1, 0), 0);
        assert_eq!(progress_percent(1, 3), 33);
        assert_eq!(item_label(4, 8), "データ4/8");
        assert_eq!(
            to_json(&["a\"b".to_owned(), "日本語".to_owned()]),
            r#"["a\"b","日本語"]"#
        );
    }
}
