use chrono::NaiveDateTime;

use crate::model::enums::UserRole;

/// users テーブルの行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub email: String,
    /// `<Base64 アプリソルト>:<argon2id ハッシュ>`
    pub password: String,
    pub role: UserRole,
    pub enabled: bool,
    pub failed_login_attempts: i32,
    pub locked_until: Option<NaiveDateTime>,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

/// INSERT する値 (id・作成日時・更新日時は DB が決める)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewUser {
    pub username: String,
    pub email: String,
    pub password: String,
    pub role: UserRole,
    pub enabled: bool,
    pub failed_login_attempts: i32,
}
