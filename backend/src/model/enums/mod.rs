//! 列挙型 (Java 版 model.enums 相当)。DB には名前の文字列 (VARCHAR) で保存する。

pub mod batch_job_status;
pub mod user_role;

pub use batch_job_status::BatchJobStatus;
pub use user_role::UserRole;

/// DB の VARCHAR 列と文字列で相互変換する列挙型に sqlx の型・デコード実装を付ける
/// (MyBatis の EnumTypeHandler 相当。未知の値はデコードエラー)。
macro_rules! varchar_enum {
    ($ty:ty) => {
        impl sqlx::Type<sqlx::Postgres> for $ty {
            fn type_info() -> sqlx::postgres::PgTypeInfo {
                <String as sqlx::Type<sqlx::Postgres>>::type_info()
            }

            fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
                <String as sqlx::Type<sqlx::Postgres>>::compatible(ty)
            }
        }

        impl<'r> sqlx::Decode<'r, sqlx::Postgres> for $ty {
            fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
                let text = <&str as sqlx::Decode<sqlx::Postgres>>::decode(value)?;
                Ok(text.parse::<$ty>()?)
            }
        }
    };
}
pub(crate) use varchar_enum;

/// 列挙型の名前として解釈できない文字列 (Java の `Enum.valueOf` の IllegalArgumentException 相当)。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("No enum constant {type_name}.{value}")]
pub struct UnknownVariant {
    pub type_name: &'static str,
    pub value: String,
}
