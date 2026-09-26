use chrono::NaiveDateTime;
use serde::Serialize;

use crate::model::entity::User;
use crate::model::enums::UserRole;
use crate::util::jackson::{FromJson, JsonObject, NotReadable};
use crate::util::json_time;
use crate::util::validation::ValidatedBody;
use crate::util::validation::rules::{PASSWORD_COMPLEXITY_REGEXP, matches_password_complexity};
use crate::util::validation::{Validate, Violations};

/// ユーザー情報のレスポンス (Java 版 `UserResponse`。パスワード等は含めない)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserResponse {
    pub id: i64,
    pub username: String,
    pub email: String,
    pub role: UserRole,
    pub enabled: bool,
    #[serde(serialize_with = "json_time::jackson::serialize")]
    pub created_at: NaiveDateTime,
    #[serde(serialize_with = "json_time::jackson::serialize")]
    pub updated_at: NaiveDateTime,
}

impl From<User> for UserResponse {
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            username: user.username,
            email: user.email,
            role: user.role,
            enabled: user.enabled,
            created_at: user.created_at,
            updated_at: user.updated_at,
        }
    }
}

const PASSWORD_MESSAGE: &str = "パスワードは英大文字・英小文字・数字・記号をそれぞれ1文字以上含む必要があります";

/// ユーザー作成リクエスト (Java 版 `CreateUserRequest`)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateUserRequest {
    pub username: String,
    pub email: String,
    pub password: String,
    pub role: UserRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateUserRequestRaw {
    pub username: Option<String>,
    pub email: Option<String>,
    pub password: Option<String>,
    pub role: Option<UserRole>,
}

impl FromJson for CreateUserRequestRaw {
    fn from_json(object: &JsonObject) -> Result<Self, NotReadable> {
        Ok(Self {
            username: object.string("username")?,
            email: object.string("email")?,
            password: object.string("password")?,
            role: object.enumeration("role")?,
        })
    }
}

impl Validate for CreateUserRequestRaw {
    fn validate(&self, v: &mut Violations) {
        // @NotBlank @Size(min = 3, max = 50)
        v.not_blank("username", self.username.as_deref(), None);
        v.size("username", self.username.as_deref(), 3, 50, None);
        // @NotBlank @Email @Size(max = 255)
        v.not_blank("email", self.email.as_deref(), None);
        v.size("email", self.email.as_deref(), 0, 255, None);
        v.email("email", self.email.as_deref(), None);
        // @NotBlank @Size(min = 8, max = 255) @Pattern(...)
        v.not_blank("password", self.password.as_deref(), None);
        v.size("password", self.password.as_deref(), 8, 255, None);
        v.pattern(
            "password",
            self.password.as_deref(),
            matches_password_complexity,
            PASSWORD_COMPLEXITY_REGEXP,
            Some(PASSWORD_MESSAGE),
        );
        // @NotNull
        v.not_null("role", self.role.as_ref(), None);
    }
}

impl ValidatedBody for CreateUserRequest {
    type Raw = CreateUserRequestRaw;

    fn from_valid(raw: CreateUserRequestRaw) -> Self {
        Self {
            username: raw.username.unwrap_or_default(),
            email: raw.email.unwrap_or_default(),
            password: raw.password.unwrap_or_default(),
            role: raw.role.unwrap_or(UserRole::User),
        }
    }
}

/// ユーザー更新リクエスト (Java 版 `UpdateUserRequest`)。null の項目は変更しない。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateUserRequest {
    pub username: Option<String>,
    pub email: Option<String>,
    pub role: Option<UserRole>,
    pub enabled: Option<bool>,
}

impl FromJson for UpdateUserRequest {
    fn from_json(object: &JsonObject) -> Result<Self, NotReadable> {
        Ok(Self {
            username: object.string("username")?,
            email: object.string("email")?,
            role: object.enumeration("role")?,
            enabled: object.boolean("enabled")?,
        })
    }
}

impl Validate for UpdateUserRequest {
    fn validate(&self, v: &mut Violations) {
        // @Size(min = 3, max = 50)
        v.size("username", self.username.as_deref(), 3, 50, None);
        // @Email @Size(max = 255)
        v.size("email", self.email.as_deref(), 0, 255, None);
        v.email("email", self.email.as_deref(), None);
    }
}

impl ValidatedBody for UpdateUserRequest {
    type Raw = Self;

    fn from_valid(raw: Self) -> Self {
        raw
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::fixtures;
    use crate::util::locale::Locale;

    fn details<T: Validate>(raw: &T) -> Vec<(String, String)> {
        let mut v = Violations::default();
        raw.validate(&mut v);
        v.into_details(Locale::Ja)
            .into_iter()
            .map(|d| (d.field, d.message))
            .collect()
    }

    #[test]
    fn user_response_serializes_like_java() {
        let mut user = fixtures::user("admin", UserRole::Admin);
        user.id = 1;
        let json = serde_json::to_string(&UserResponse::from(user)).unwrap();
        assert_eq!(
            json,
            r#"{"id":1,"username":"admin","email":"admin@example.com","role":"ADMIN","enabled":true,"createdAt":"2026-04-25T10:00:00.12","updatedAt":"2026-04-25T10:00:00.12"}"#
        );
    }

    #[test]
    fn create_request_reads_and_converts() {
        let object = JsonObject::parse(
            br#"{"username":"alice","email":"a@example.com","password":"Password1!","role":"ADMIN"}"#,
        )
        .unwrap();
        let raw = CreateUserRequestRaw::from_json(&object).unwrap();
        assert!(details(&raw).is_empty());
        assert_eq!(
            CreateUserRequest::from_valid(raw),
            CreateUserRequest {
                username: "alice".into(),
                email: "a@example.com".into(),
                password: "Password1!".into(),
                role: UserRole::Admin,
            }
        );
        assert!(CreateUserRequestRaw::from_json(&JsonObject::parse(br#"{"username":{}}"#).unwrap()).is_err());
        assert!(CreateUserRequestRaw::from_json(&JsonObject::parse(br#"{"email":[]}"#).unwrap()).is_err());
        assert!(CreateUserRequestRaw::from_json(&JsonObject::parse(br#"{"password":[]}"#).unwrap()).is_err());
        assert!(CreateUserRequestRaw::from_json(&JsonObject::parse(br#"{"role":"GUEST"}"#).unwrap()).is_err());
    }

    #[test]
    fn create_request_validation_messages() {
        let raw = CreateUserRequestRaw {
            username: Some(" ".into()),
            email: Some("bad".into()),
            password: Some("short".into()),
            role: None,
        };
        assert_eq!(
            details(&raw),
            [
                ("username".to_owned(), "空白は許可されていません".to_owned()),
                (
                    "email".to_owned(),
                    "電子メールアドレスとして正しい形式にしてください".to_owned()
                ),
                (
                    "password".to_owned(),
                    "8 から 255 の間のサイズにしてください".to_owned()
                ),
                ("role".to_owned(), "null は許可されていません".to_owned()),
            ]
        );
        let weak = CreateUserRequestRaw {
            username: Some("alice".into()),
            email: Some("a@example.com".into()),
            password: Some("password1".into()),
            role: Some(UserRole::User),
        };
        assert_eq!(details(&weak), [("password".to_owned(), PASSWORD_MESSAGE.to_owned())]);
    }

    #[test]
    fn update_request_reads_and_validates() {
        let object = JsonObject::parse(br#"{"username":"ab","email":"x","role":"MANAGER","enabled":"   "}"#).unwrap();
        let raw = UpdateUserRequest::from_json(&object).unwrap();
        assert_eq!(raw.role, Some(UserRole::Manager));
        assert_eq!(raw.enabled, None);
        assert_eq!(
            details(&raw),
            [
                ("username".to_owned(), "3 から 50 の間のサイズにしてください".to_owned()),
                (
                    "email".to_owned(),
                    "電子メールアドレスとして正しい形式にしてください".to_owned()
                ),
            ]
        );
        // null の項目は検証しない。空文字の email も通る (Java 版の癖)
        assert!(details(&UpdateUserRequest::default()).is_empty());
        let empty_email = UpdateUserRequest {
            email: Some(String::new()),
            ..UpdateUserRequest::default()
        };
        assert!(details(&empty_email).is_empty());
        assert_eq!(UpdateUserRequest::from_valid(empty_email.clone()), empty_email);
        for body in [
            &br#"{"username":[]}"#[..],
            br#"{"email":{}}"#,
            br#"{"role":9}"#,
            br#"{"enabled":"x"}"#,
        ] {
            assert!(UpdateUserRequest::from_json(&JsonObject::parse(body).unwrap()).is_err());
        }
    }
}
