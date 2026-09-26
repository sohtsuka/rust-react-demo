use chrono::NaiveDateTime;
use serde::Serialize;

use crate::model::enums::BatchJobStatus;
use crate::util::jackson::{FromJson, JsonObject, NotReadable};
use crate::util::json_time;
use crate::util::validation::ValidatedBody;
use crate::util::validation::{Validate, Violations};

/// オンラインバッチの起動リクエスト (Java 版 `StartOnlineBatchRequest`)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOnlineBatchRequest {
    pub job_name: String,
    pub total_items: i32,
    pub failure_at_item: Option<i32>,
    /// 省略時はサービスで既定値 (400ms) にする
    pub processing_delay_ms: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOnlineBatchRequestRaw {
    pub job_name: Option<String>,
    pub total_items: Option<i32>,
    pub failure_at_item: Option<i32>,
    pub processing_delay_ms: Option<i32>,
}

impl FromJson for StartOnlineBatchRequestRaw {
    fn from_json(object: &JsonObject) -> Result<Self, NotReadable> {
        Ok(Self {
            job_name: object.string("jobName")?,
            total_items: object.integer("totalItems")?,
            failure_at_item: object.integer("failureAtItem")?,
            processing_delay_ms: object.integer("processingDelayMs")?,
        })
    }
}

impl Validate for StartOnlineBatchRequestRaw {
    fn validate(&self, v: &mut Violations) {
        // @NotBlank(message = "ジョブ名は必須です") @Size(max = 40, message = "40文字以内で入力してください")
        v.not_blank("jobName", self.job_name.as_deref(), Some("ジョブ名は必須です"));
        v.size(
            "jobName",
            self.job_name.as_deref(),
            0,
            40,
            Some("40文字以内で入力してください"),
        );
        // @NotNull(message = "処理件数は必須です") @Min(1) @Max(50)
        v.not_null("totalItems", self.total_items.as_ref(), Some("処理件数は必須です"));
        v.min("totalItems", self.total_items.map(i64::from), 1, None);
        v.max("totalItems", self.total_items.map(i64::from), 50, None);
        // @Min(1) @Max(50)
        v.min("failureAtItem", self.failure_at_item.map(i64::from), 1, None);
        v.max("failureAtItem", self.failure_at_item.map(i64::from), 50, None);
        // @Min(0) @Max(2000)
        v.min("processingDelayMs", self.processing_delay_ms.map(i64::from), 0, None);
        v.max("processingDelayMs", self.processing_delay_ms.map(i64::from), 2000, None);
    }
}

impl ValidatedBody for StartOnlineBatchRequest {
    type Raw = StartOnlineBatchRequestRaw;

    fn from_valid(raw: StartOnlineBatchRequestRaw) -> Self {
        Self {
            job_name: raw.job_name.unwrap_or_default(),
            total_items: raw.total_items.unwrap_or_default(),
            failure_at_item: raw.failure_at_item,
            processing_delay_ms: raw.processing_delay_ms,
        }
    }
}

/// オンラインバッチのジョブ (Java 版 `OnlineBatchJobResponse`)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineBatchJobResponse {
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
    #[serde(serialize_with = "json_time::jackson::serialize")]
    pub created_at: NaiveDateTime,
    #[serde(serialize_with = "json_time::jackson::option::serialize")]
    pub started_at: Option<NaiveDateTime>,
    #[serde(serialize_with = "json_time::jackson::option::serialize")]
    pub completed_at: Option<NaiveDateTime>,
    pub recent_events: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::locale::Locale;

    fn details(raw: &StartOnlineBatchRequestRaw) -> Vec<(String, String)> {
        let mut v = Violations::default();
        raw.validate(&mut v);
        v.into_details(Locale::En)
            .into_iter()
            .map(|d| (d.field, d.message))
            .collect()
    }

    fn raw(json: &str) -> StartOnlineBatchRequestRaw {
        StartOnlineBatchRequestRaw::from_json(&JsonObject::parse(json.as_bytes()).unwrap()).unwrap()
    }

    #[test]
    fn reads_and_converts() {
        let r = raw(r#"{"jobName":"x","totalItems":"2","failureAtItem":2.5,"processingDelayMs":null}"#);
        assert!(details(&r).is_empty());
        assert_eq!(
            StartOnlineBatchRequest::from_valid(r),
            StartOnlineBatchRequest {
                job_name: "x".into(),
                total_items: 2,
                failure_at_item: Some(2),
                processing_delay_ms: None,
            }
        );
        for body in [
            r#"{"jobName":[]}"#,
            r#"{"totalItems":"abc"}"#,
            r#"{"failureAtItem":true}"#,
            r#"{"processingDelayMs":{}}"#,
        ] {
            assert!(StartOnlineBatchRequestRaw::from_json(&JsonObject::parse(body.as_bytes()).unwrap()).is_err());
        }
    }

    #[test]
    fn validation_messages() {
        assert_eq!(
            details(&raw(r#"{"jobName":" ","processingDelayMs":-1}"#)),
            [
                ("jobName".to_owned(), "ジョブ名は必須です".to_owned()),
                ("totalItems".to_owned(), "処理件数は必須です".to_owned()),
                (
                    "processingDelayMs".to_owned(),
                    "must be greater than or equal to 0".to_owned()
                ),
            ]
        );
        assert_eq!(
            details(&raw(&format!(
                r#"{{"jobName":"{}","totalItems":51,"failureAtItem":0,"processingDelayMs":2001}}"#,
                "a".repeat(41)
            ))),
            [
                ("jobName".to_owned(), "40文字以内で入力してください".to_owned()),
                ("totalItems".to_owned(), "must be less than or equal to 50".to_owned()),
                (
                    "failureAtItem".to_owned(),
                    "must be greater than or equal to 1".to_owned()
                ),
                (
                    "processingDelayMs".to_owned(),
                    "must be less than or equal to 2000".to_owned()
                ),
            ]
        );
        assert_eq!(
            details(&raw(r#"{"jobName":"x","totalItems":0,"failureAtItem":51}"#)),
            [
                ("totalItems".to_owned(), "must be greater than or equal to 1".to_owned()),
                (
                    "failureAtItem".to_owned(),
                    "must be less than or equal to 50".to_owned()
                ),
            ]
        );
    }
}
