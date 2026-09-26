use crate::util::jackson::{FromJson, JsonObject, NotReadable};
use crate::util::validation::ValidatedBody;
use crate::util::validation::{Validate, Violations};

/// ログインリクエスト (Java 版 `LoginRequest`)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginRequestRaw {
    pub username: Option<String>,
    pub password: Option<String>,
}

impl FromJson for LoginRequestRaw {
    fn from_json(object: &JsonObject) -> Result<Self, NotReadable> {
        Ok(Self {
            username: object.string("username")?,
            password: object.string("password")?,
        })
    }
}

impl Validate for LoginRequestRaw {
    fn validate(&self, v: &mut Violations) {
        v.not_blank("username", self.username.as_deref(), None);
        v.not_blank("password", self.password.as_deref(), None);
    }
}

impl ValidatedBody for LoginRequest {
    type Raw = LoginRequestRaw;

    fn from_valid(raw: LoginRequestRaw) -> Self {
        Self {
            username: raw.username.unwrap_or_default(),
            password: raw.password.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::locale::Locale;

    #[test]
    fn reads_validates_and_converts() {
        let raw =
            LoginRequestRaw::from_json(&JsonObject::parse(br#"{"username":"admin","password":"x"}"#).unwrap()).unwrap();
        let mut v = Violations::default();
        raw.validate(&mut v);
        assert!(v.is_empty());
        assert_eq!(
            LoginRequest::from_valid(raw),
            LoginRequest {
                username: "admin".into(),
                password: "x".into()
            }
        );
    }

    #[test]
    fn both_fields_are_required() {
        let raw = LoginRequestRaw::from_json(&JsonObject::parse(b"{}").unwrap()).unwrap();
        let mut v = Violations::default();
        raw.validate(&mut v);
        let fields: Vec<String> = v.into_details(Locale::En).into_iter().map(|d| d.field).collect();
        assert_eq!(fields, ["username", "password"]);
        assert!(LoginRequestRaw::from_json(&JsonObject::parse(br#"{"password":[]}"#).unwrap()).is_err());
        assert!(LoginRequestRaw::from_json(&JsonObject::parse(br#"{"username":[]}"#).unwrap()).is_err());
    }
}
