use async_trait::async_trait;
use chrono::NaiveDateTime;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};

use crate::model::entity::{NewUser, User};
use crate::model::enums::UserRole;

/// users テーブルへのアクセスを、トランザクション単位で提供する。
///
/// Java 版 `UserServiceImpl` はクラス全体が `@Transactional` なので、Service のメソッドごとに
/// [`UserStore::begin`] でトランザクションを開始し、最後に [`UserRepository::commit`] する。
/// commit せずに破棄するとロールバックされる。commit は所有権ごと消費するため、確定後は使えない。
#[async_trait]
pub trait UserStore: Send + Sync {
    async fn begin(&self) -> Result<Box<dyn UserRepository>, sqlx::Error>;
}

/// 1 つのトランザクションの中で users テーブルを操作する (Java 版 `UserRepository` Mapper 相当)。
#[async_trait]
pub trait UserRepository: Send {
    async fn find_by_id(&mut self, id: i64) -> Result<Option<User>, sqlx::Error>;
    async fn find_by_username(&mut self, username: &str) -> Result<Option<User>, sqlx::Error>;
    async fn find_by_email(&mut self, email: &str) -> Result<Option<User>, sqlx::Error>;
    /// id 順に `offset` 件目から `limit` 件
    async fn find_all(&mut self, offset: i32, limit: i32) -> Result<Vec<User>, sqlx::Error>;
    async fn count(&mut self) -> Result<i64, sqlx::Error>;
    async fn exists_by_username(&mut self, username: &str) -> Result<bool, sqlx::Error>;
    async fn exists_by_email(&mut self, email: &str) -> Result<bool, sqlx::Error>;
    /// 作成したユーザーの id を返す
    async fn insert(&mut self, user: &NewUser) -> Result<i64, sqlx::Error>;
    /// username / email / role / enabled を更新する
    async fn update(&mut self, user: &User) -> Result<(), sqlx::Error>;
    async fn delete_by_id(&mut self, id: i64) -> Result<(), sqlx::Error>;
    async fn increment_failed_login_attempts(&mut self, username: &str) -> Result<(), sqlx::Error>;
    async fn lock_account(&mut self, username: &str, locked_until: NaiveDateTime) -> Result<(), sqlx::Error>;
    /// 失敗回数を 0 に戻し、ロックを解除する
    async fn reset_failed_login_attempts(&mut self, username: &str) -> Result<(), sqlx::Error>;
    /// トランザクションを確定する
    async fn commit(self: Box<Self>) -> Result<(), sqlx::Error>;
}

pub struct PgUserStore {
    pool: PgPool,
}

impl PgUserStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl UserStore for PgUserStore {
    async fn begin(&self) -> Result<Box<dyn UserRepository>, sqlx::Error> {
        Ok(Box::new(PgUserRepository {
            tx: self.pool.begin().await?,
        }))
    }
}

struct PgUserRepository {
    tx: Transaction<'static, Postgres>,
}

impl PgUserRepository {
    fn conn(&mut self) -> &mut PgConnection {
        &mut self.tx
    }
}

#[async_trait]
impl UserRepository for PgUserRepository {
    async fn find_by_id(&mut self, id: i64) -> Result<Option<User>, sqlx::Error> {
        sqlx::query_as!(
            User,
            r#"SELECT id, username, email, password, role AS "role: UserRole", enabled,
                      failed_login_attempts, locked_until, created_at, updated_at
               FROM users
               WHERE id = $1"#,
            id
        )
        .fetch_optional(self.conn())
        .await
    }

    async fn find_by_username(&mut self, username: &str) -> Result<Option<User>, sqlx::Error> {
        sqlx::query_as!(
            User,
            r#"SELECT id, username, email, password, role AS "role: UserRole", enabled,
                      failed_login_attempts, locked_until, created_at, updated_at
               FROM users
               WHERE username = $1"#,
            username
        )
        .fetch_optional(self.conn())
        .await
    }

    async fn find_by_email(&mut self, email: &str) -> Result<Option<User>, sqlx::Error> {
        sqlx::query_as!(
            User,
            r#"SELECT id, username, email, password, role AS "role: UserRole", enabled,
                      failed_login_attempts, locked_until, created_at, updated_at
               FROM users
               WHERE email = $1"#,
            email
        )
        .fetch_optional(self.conn())
        .await
    }

    async fn find_all(&mut self, offset: i32, limit: i32) -> Result<Vec<User>, sqlx::Error> {
        // 負の値は Java 版と同様に PostgreSQL がエラーにする
        sqlx::query_as!(
            User,
            r#"SELECT id, username, email, password, role AS "role: UserRole", enabled,
                      failed_login_attempts, locked_until, created_at, updated_at
               FROM users
               ORDER BY id
               LIMIT $1 OFFSET $2"#,
            i64::from(limit),
            i64::from(offset)
        )
        .fetch_all(self.conn())
        .await
    }

    async fn count(&mut self) -> Result<i64, sqlx::Error> {
        sqlx::query_scalar!(r#"SELECT COUNT(*) AS "count!" FROM users"#)
            .fetch_one(self.conn())
            .await
    }

    async fn exists_by_username(&mut self, username: &str) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM users WHERE username = $1) AS "exists!""#,
            username
        )
        .fetch_one(self.conn())
        .await
    }

    async fn exists_by_email(&mut self, email: &str) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM users WHERE email = $1) AS "exists!""#,
            email
        )
        .fetch_one(self.conn())
        .await
    }

    async fn insert(&mut self, user: &NewUser) -> Result<i64, sqlx::Error> {
        sqlx::query_scalar!(
            r#"INSERT INTO users (username, email, password, role, enabled, failed_login_attempts,
                                  created_at, updated_at)
               VALUES ($1, $2, $3, $4, $5, $6, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
               RETURNING id"#,
            user.username,
            user.email,
            user.password,
            user.role.as_str(),
            user.enabled,
            user.failed_login_attempts
        )
        .fetch_one(self.conn())
        .await
    }

    async fn update(&mut self, user: &User) -> Result<(), sqlx::Error> {
        sqlx::query!(
            r#"UPDATE users
               SET username   = $1,
                   email      = $2,
                   role       = $3,
                   enabled    = $4,
                   updated_at = CURRENT_TIMESTAMP
               WHERE id = $5"#,
            user.username,
            user.email,
            user.role.as_str(),
            user.enabled,
            user.id
        )
        .execute(self.conn())
        .await
        .map(drop)
    }

    async fn delete_by_id(&mut self, id: i64) -> Result<(), sqlx::Error> {
        sqlx::query!("DELETE FROM users WHERE id = $1", id)
            .execute(self.conn())
            .await
            .map(drop)
    }

    async fn increment_failed_login_attempts(&mut self, username: &str) -> Result<(), sqlx::Error> {
        sqlx::query!(
            r#"UPDATE users
               SET failed_login_attempts = failed_login_attempts + 1,
                   updated_at            = CURRENT_TIMESTAMP
               WHERE username = $1"#,
            username
        )
        .execute(self.conn())
        .await
        .map(drop)
    }

    async fn lock_account(&mut self, username: &str, locked_until: NaiveDateTime) -> Result<(), sqlx::Error> {
        sqlx::query!(
            r#"UPDATE users
               SET locked_until = $1,
                   updated_at   = CURRENT_TIMESTAMP
               WHERE username = $2"#,
            locked_until,
            username
        )
        .execute(self.conn())
        .await
        .map(drop)
    }

    async fn reset_failed_login_attempts(&mut self, username: &str) -> Result<(), sqlx::Error> {
        sqlx::query!(
            r#"UPDATE users
               SET failed_login_attempts = 0,
                   locked_until          = NULL,
                   updated_at            = CURRENT_TIMESTAMP
               WHERE username = $1"#,
            username
        )
        .execute(self.conn())
        .await
        .map(drop)
    }

    async fn commit(self: Box<Self>) -> Result<(), sqlx::Error> {
        self.tx.commit().await
    }
}
