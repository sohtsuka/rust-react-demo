use serde::Serialize;

use crate::util::json_time;

/// エラーレスポンス (Java 版 `ErrorResponse` record と同じ項目・順序)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorResponse {
    pub code: String,
    pub message: String,
    /// 空でも `[]` を出力する
    pub details: Vec<ErrorDetail>,
    /// `Instant.toString()` 形式の UTC 日時
    pub timestamp: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorDetail {
    pub field: String,
    pub message: String,
}

impl ErrorResponse {
    pub fn of(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::with_details(code, message, Vec::new())
    }

    pub fn with_details(code: impl Into<String>, message: impl Into<String>, details: Vec<ErrorDetail>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
            timestamp: json_time::format_instant(&json_time::now_utc()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_in_java_field_order_with_empty_details() {
        let mut response = ErrorResponse::of("UNAUTHORIZED", "認証が必要です");
        assert!(response.timestamp.ends_with('Z'));
        response.timestamp = "2026-01-01T00:00:00Z".into();
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"code":"UNAUTHORIZED","message":"認証が必要です","details":[],"timestamp":"2026-01-01T00:00:00Z"}"#
        );
    }

    #[test]
    fn with_details_keeps_details() {
        let detail = ErrorDetail {
            field: "email".into(),
            message: "m".into(),
        };
        let response = ErrorResponse::with_details("VALIDATION_ERROR", "x", vec![detail.clone()]);
        assert_eq!(response.details, vec![detail]);
        assert_eq!(
            serde_json::to_value(&response.details).unwrap(),
            serde_json::json!([{"field": "email", "message": "m"}])
        );
    }
}
