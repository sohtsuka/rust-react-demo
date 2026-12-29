use time::macros::datetime;

use crate::model::entity::User;
use crate::model::enums::UserRole;

/// テスト用のユーザー (id は 0、パスワードは照合できない値)。
pub fn user(username: &str, role: UserRole) -> User {
    let at = datetime!(2026-04-25 10:00:00.120000);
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
