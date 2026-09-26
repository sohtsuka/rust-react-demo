use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::{UnknownVariant, varchar_enum};

/// ユーザーロール。JSON・DB とも `ADMIN` / `MANAGER` / `USER`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UserRole {
    Admin,
    Manager,
    User,
}

impl UserRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "ADMIN",
            Self::Manager => "MANAGER",
            Self::User => "USER",
        }
    }
}

impl FromStr for UserRole {
    type Err = UnknownVariant;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "ADMIN" => Ok(Self::Admin),
            "MANAGER" => Ok(Self::Manager),
            "USER" => Ok(Self::User),
            _ => Err(UnknownVariant {
                type_name: "UserRole",
                value: value.to_owned(),
            }),
        }
    }
}

varchar_enum!(UserRole);

impl crate::util::jackson::JacksonEnum for UserRole {
    const VARIANTS: &'static [Self] = &[Self::Admin, Self::Manager, Self::User];

    fn name(self) -> &'static str {
        self.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_and_from_names() {
        for role in [UserRole::Admin, UserRole::Manager, UserRole::User] {
            assert_eq!(role.as_str().parse::<UserRole>(), Ok(role));
            assert_eq!(serde_json::to_value(role).unwrap(), role.as_str());
            assert_eq!(serde_json::from_value::<UserRole>(role.as_str().into()).unwrap(), role);
        }
    }

    #[test]
    fn rejects_unknown_names() {
        // Java の Enum.valueOf と同様に大文字小文字を区別する
        assert_eq!(
            "admin".parse::<UserRole>().unwrap_err().to_string(),
            "No enum constant UserRole.admin"
        );
        assert!(serde_json::from_value::<UserRole>("GUEST".into()).is_err());
    }

    #[test]
    fn is_stored_as_text_compatible_column() {
        use sqlx::Type;
        use sqlx::postgres::Postgres;

        let text = <String as Type<Postgres>>::type_info();
        assert_eq!(<UserRole as Type<Postgres>>::type_info(), text);
        assert!(<UserRole as Type<Postgres>>::compatible(&text));
        assert!(!<UserRole as Type<Postgres>>::compatible(
            &<i32 as Type<Postgres>>::type_info()
        ));
    }
}
