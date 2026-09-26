//! オンラインバッチ API (Java 版 `OnlineBatchController`)。

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;

use crate::controller::params::PathId;
use crate::exception::AppError;
use crate::model::dto::api_response::ApiResponse;
use crate::model::dto::online_batch::{OnlineBatchJobResponse, StartOnlineBatchRequest};
use crate::state::AppState;
use crate::web::json_body::ValidatedJson;

/// `GET /api/v1/online-batch-jobs`
pub async fn list(State(state): State<AppState>) -> Result<Json<ApiResponse<Vec<OnlineBatchJobResponse>>>, AppError> {
    Ok(Json(ApiResponse::of(state.batch_service.find_all().await?)))
}

/// `GET /api/v1/online-batch-jobs/{id}`
pub async fn get(
    State(state): State<AppState>,
    PathId(id): PathId,
) -> Result<Json<ApiResponse<OnlineBatchJobResponse>>, AppError> {
    Ok(Json(ApiResponse::of(state.batch_service.find_by_id(id).await?)))
}

/// `POST /api/v1/online-batch-jobs`
pub async fn start(
    State(state): State<AppState>,
    ValidatedJson(request): ValidatedJson<StartOnlineBatchRequest>,
) -> Result<(StatusCode, Json<ApiResponse<OnlineBatchJobResponse>>), AppError> {
    let started = state.batch_service.start(request).await?;
    Ok((StatusCode::CREATED, Json(ApiResponse::of(started))))
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use crate::test_support::api::TestApp;

    #[tokio::test(start_paused = true)]
    async fn start_list_and_get() {
        let app = TestApp::new();
        let cookie = app.login_cookie("user1");
        let started = app
            .send(
                Method::POST,
                "/api/v1/online-batch-jobs",
                Some(&cookie),
                Some(r#"{"jobName":"売上CSV取込デモ","totalItems":2,"failureAtItem":null,"processingDelayMs":0}"#),
            )
            .await;
        assert_eq!(started.status, 201);
        let id = started.json()["data"]["id"].as_i64().unwrap();
        assert_eq!(started.json()["data"]["status"], "ACCEPTED");

        let list = app
            .send(Method::GET, "/api/v1/online-batch-jobs", Some(&cookie), None)
            .await;
        assert_eq!(list.json()["data"][0]["id"], id);
        let get = app
            .send(
                Method::GET,
                &format!("/api/v1/online-batch-jobs/{id}"),
                Some(&cookie),
                None,
            )
            .await;
        assert_eq!(get.status, 200);
        let missing = app
            .send(Method::GET, "/api/v1/online-batch-jobs/99", Some(&cookie), None)
            .await;
        assert_eq!(
            (missing.status.as_u16(), missing.json()["code"].clone()),
            (404, "BATCH_JOB_NOT_FOUND".into())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn start_errors() {
        let app = TestApp::new();
        let cookie = app.login_cookie("user1");
        let invalid = app
            .send(
                Method::POST,
                "/api/v1/online-batch-jobs",
                Some(&cookie),
                Some(r#"{"jobName":""}"#),
            )
            .await;
        assert_eq!(invalid.status, 400);
        let beyond = app
            .send(
                Method::POST,
                "/api/v1/online-batch-jobs",
                Some(&cookie),
                Some(r#"{"jobName":"x","totalItems":2,"failureAtItem":3}"#),
            )
            .await;
        assert_eq!(beyond.status, 400);
        assert_eq!(
            beyond.json()["message"],
            "失敗させる件番は処理件数以下で指定してください"
        );
        assert_eq!(beyond.json()["details"], serde_json::json!([]));

        app.batches.fail_from("find_all", 1);
        let list = app
            .send(Method::GET, "/api/v1/online-batch-jobs", Some(&cookie), None)
            .await;
        assert_eq!(list.status, 500);
    }
}
