use chrono::NaiveDate;

use crate::model::entity::User;
use crate::model::enums::UserRole;

/// テスト用のユーザー (id は 0、パスワードは照合できない値)。
pub fn user(username: &str, role: UserRole) -> User {
    let at = NaiveDate::from_ymd_opt(2026, 4, 25)
        .unwrap()
        .and_hms_micro_opt(10, 0, 0, 120_000)
        .unwrap();
    User {
        id: 0,
        username: username.to_owned(),
        email: format!("{username}@example.com"),
        password: "salt:hash".to_owned(),
        role,
        enabled: true,
        failed_login_attempts: 0,
        locked_until: None,
        created_at: at,
        updated_at: at,
    }
}
