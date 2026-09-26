use std::str::FromStr;

use serde::Serialize;

use super::{UnknownVariant, varchar_enum};

/// オンラインバッチのジョブ状態。JSON・DB とも名前の文字列。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BatchJobStatus {
    Accepted,
    Running,
    Completed,
    Failed,
}

impl BatchJobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "ACCEPTED",
            Self::Running => "RUNNING",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
        }
    }
}

impl FromStr for BatchJobStatus {
    type Err = UnknownVariant;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "ACCEPTED" => Ok(Self::Accepted),
            "RUNNING" => Ok(Self::Running),
            "COMPLETED" => Ok(Self::Completed),
            "FAILED" => Ok(Self::Failed),
            _ => Err(UnknownVariant {
                type_name: "BatchJobStatus",
                value: value.to_owned(),
            }),
        }
    }
}

varchar_enum!(BatchJobStatus);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_and_from_names() {
        for status in [
            BatchJobStatus::Accepted,
            BatchJobStatus::Running,
            BatchJobStatus::Completed,
            BatchJobStatus::Failed,
        ] {
            assert_eq!(status.as_str().parse::<BatchJobStatus>(), Ok(status));
            assert_eq!(serde_json::to_value(status).unwrap(), status.as_str());
        }
    }

    #[test]
    fn rejects_unknown_names() {
        assert_eq!(
            "DONE".parse::<BatchJobStatus>().unwrap_err().to_string(),
            "No enum constant BatchJobStatus.DONE"
        );
    }

    #[test]
    fn is_stored_as_text_compatible_column() {
        use sqlx::Type;
        use sqlx::postgres::Postgres;

        let text = <String as Type<Postgres>>::type_info();
        assert_eq!(<BatchJobStatus as Type<Postgres>>::type_info(), text);
        assert!(<BatchJobStatus as Type<Postgres>>::compatible(&text));
        assert!(!<BatchJobStatus as Type<Postgres>>::compatible(&<i32 as Type<
            Postgres,
        >>::type_info(
        )));
    }
}
