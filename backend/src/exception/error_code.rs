use axum::http::StatusCode;

/// エラーコード (Java 版 `ErrorCode` enum と同じコード・メッセージ・ステータス)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    // 認証・認可
    InvalidCredentials,
    AccountLocked,
    AccountDisabled,
    Unauthorized,
    Forbidden,
    // リソース
    UserNotFound,
    BatchJobNotFound,
    // 重複
    UsernameAlreadyExists,
    EmailAlreadyExists,
    // バリデーション
    ValidationError,
    // レート制限
    RateLimitExceeded,
    // サーバーエラー
    InternalServerError,
}

impl ErrorCode {
    pub const ALL: [Self; 12] = [
        Self::InvalidCredentials,
        Self::AccountLocked,
        Self::AccountDisabled,
        Self::Unauthorized,
        Self::Forbidden,
        Self::UserNotFound,
        Self::BatchJobNotFound,
        Self::UsernameAlreadyExists,
        Self::EmailAlreadyExists,
        Self::ValidationError,
        Self::RateLimitExceeded,
        Self::InternalServerError,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidCredentials => "INVALID_CREDENTIALS",
            Self::AccountLocked => "ACCOUNT_LOCKED",
            Self::AccountDisabled => "ACCOUNT_DISABLED",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::Forbidden => "FORBIDDEN",
            Self::UserNotFound => "USER_NOT_FOUND",
            Self::BatchJobNotFound => "BATCH_JOB_NOT_FOUND",
            Self::UsernameAlreadyExists => "USERNAME_ALREADY_EXISTS",
            Self::EmailAlreadyExists => "EMAIL_ALREADY_EXISTS",
            Self::ValidationError => "VALIDATION_ERROR",
            Self::RateLimitExceeded => "RATE_LIMIT_EXCEEDED",
            Self::InternalServerError => "INTERNAL_SERVER_ERROR",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::InvalidCredentials => "ユーザー名またはパスワードが正しくありません",
            Self::AccountLocked => "アカウントがロックされています。しばらく待ってから再試行してください",
            Self::AccountDisabled => "アカウントが無効化されています",
            Self::Unauthorized => "認証が必要です",
            Self::Forbidden => "この操作を行う権限がありません",
            Self::UserNotFound => "ユーザーが見つかりません",
            Self::BatchJobNotFound => "バッチジョブが見つかりません",
            Self::UsernameAlreadyExists => "このユーザー名はすでに使用されています",
            Self::EmailAlreadyExists => "このメールアドレスはすでに使用されています",
            Self::ValidationError => "入力内容に誤りがあります",
            Self::RateLimitExceeded => "リクエストが多すぎます。しばらく待ってから再試行してください",
            Self::InternalServerError => "サーバー内部エラーが発生しました",
        }
    }

    pub fn status(self) -> StatusCode {
        match self {
            Self::InvalidCredentials | Self::AccountLocked | Self::AccountDisabled | Self::Unauthorized => {
                StatusCode::UNAUTHORIZED
            }
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::UserNotFound | Self::BatchJobNotFound => StatusCode::NOT_FOUND,
            Self::UsernameAlreadyExists | Self::EmailAlreadyExists => StatusCode::CONFLICT,
            Self::ValidationError => StatusCode::BAD_REQUEST,
            Self::RateLimitExceeded => StatusCode::TOO_MANY_REQUESTS,
            Self::InternalServerError => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_java_error_code_table() {
        let table: Vec<(&str, &str, u16)> = ErrorCode::ALL
            .iter()
            .map(|c| (c.code(), c.message(), c.status().as_u16()))
            .collect();
        assert_eq!(
            table,
            vec![
                (
                    "INVALID_CREDENTIALS",
                    "ユーザー名またはパスワードが正しくありません",
                    401
                ),
                (
                    "ACCOUNT_LOCKED",
                    "アカウントがロックされています。しばらく待ってから再試行してください",
                    401
                ),
                ("ACCOUNT_DISABLED", "アカウントが無効化されています", 401),
                ("UNAUTHORIZED", "認証が必要です", 401),
                ("FORBIDDEN", "この操作を行う権限がありません", 403),
                ("USER_NOT_FOUND", "ユーザーが見つかりません", 404),
                ("BATCH_JOB_NOT_FOUND", "バッチジョブが見つかりません", 404),
                ("USERNAME_ALREADY_EXISTS", "このユーザー名はすでに使用されています", 409),
                (
                    "EMAIL_ALREADY_EXISTS",
                    "このメールアドレスはすでに使用されています",
                    409
                ),
                ("VALIDATION_ERROR", "入力内容に誤りがあります", 400),
                (
                    "RATE_LIMIT_EXCEEDED",
                    "リクエストが多すぎます。しばらく待ってから再試行してください",
                    429
                ),
                ("INTERNAL_SERVER_ERROR", "サーバー内部エラーが発生しました", 500),
            ]
        );
    }
}
