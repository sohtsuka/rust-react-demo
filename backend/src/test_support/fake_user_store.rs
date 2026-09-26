//! メモリ上で動く UserStore の偽物。任意の操作を失敗させることもできる。
//! トランザクションは再現しない (変更は即時反映、commit は何もしない)。

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::NaiveDateTime;

use crate::model::entity::{NewUser, User};
use crate::repository::{UserRepository, UserStore};

#[derive(Default)]
struct Inner {
    users: Vec<User>,
    next_id: i64,
    fail_on: HashSet<&'static str>,
    calls: Vec<String>,
    /// find_by_id がこの回数目 (1 始まり) 以降は None を返す
    find_by_id_missing_from: Option<usize>,
    find_by_id_count: usize,
}

#[derive(Clone, Default)]
pub struct FakeUserStore {
    inner: Arc<Mutex<Inner>>,
}

impl FakeUserStore {
    pub fn with_users(users: Vec<User>) -> Self {
        let store = Self::default();
        for user in users {
            store.add(user);
        }
        store
    }

    /// ユーザーを追加し、振った id を返す。
    pub fn add(&self, mut user: User) -> i64 {
        let mut inner = self.inner.lock().unwrap();
        inner.next_id += 1;
        user.id = inner.next_id;
        inner.users.push(user);
        inner.next_id
    }

    pub fn user(&self, username: &str) -> Option<User> {
        self.inner
            .lock()
            .unwrap()
            .users
            .iter()
            .find(|u| u.username == username)
            .cloned()
    }

    /// 指定の操作 (メソッド名。"begin" / "commit" も可) を失敗させる。
    pub fn fail_on(&self, operation: &'static str) {
        self.inner.lock().unwrap().fail_on.insert(operation);
    }

    /// find_by_id が n 回目以降は None を返すようにする (書き込み直後に行が消えた状況の再現)。
    pub fn find_by_id_missing_from(&self, nth_call: usize) {
        self.inner.lock().unwrap().find_by_id_missing_from = Some(nth_call);
    }

    /// 呼ばれた操作の記録 (例: "increment_failed_login_attempts(admin)")。
    pub fn calls(&self) -> Vec<String> {
        self.inner.lock().unwrap().calls.clone()
    }

    fn record(&self, call: String, operation: &'static str) -> Result<(), sqlx::Error> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.push(call);
        if inner.fail_on.contains(operation) {
            return Err(sqlx::Error::Protocol(format!("injected failure: {operation}")));
        }
        Ok(())
    }

    fn with<T>(&self, f: impl FnOnce(&mut Vec<User>) -> T) -> T {
        f(&mut self.inner.lock().unwrap().users)
    }
}

#[async_trait]
impl UserStore for FakeUserStore {
    async fn begin(&self) -> Result<Box<dyn UserRepository>, sqlx::Error> {
        self.record("begin".into(), "begin")?;
        Ok(Box::new(self.clone()))
    }
}

#[async_trait]
impl UserRepository for FakeUserStore {
    async fn find_by_id(&mut self, id: i64) -> Result<Option<User>, sqlx::Error> {
        self.record(format!("find_by_id({id})"), "find_by_id")?;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.find_by_id_count += 1;
            if inner
                .find_by_id_missing_from
                .is_some_and(|n| inner.find_by_id_count >= n)
            {
                return Ok(None);
            }
        }
        Ok(self.with(|users| users.iter().find(|u| u.id == id).cloned()))
    }

    async fn find_by_username(&mut self, username: &str) -> Result<Option<User>, sqlx::Error> {
        self.record(format!("find_by_username({username})"), "find_by_username")?;
        Ok(self.with(|users| users.iter().find(|u| u.username == username).cloned()))
    }

    async fn find_by_email(&mut self, email: &str) -> Result<Option<User>, sqlx::Error> {
        self.record(format!("find_by_email({email})"), "find_by_email")?;
        Ok(self.with(|users| users.iter().find(|u| u.email == email).cloned()))
    }

    async fn find_all(&mut self, offset: i32, limit: i32) -> Result<Vec<User>, sqlx::Error> {
        self.record(format!("find_all({offset}, {limit})"), "find_all")?;
        if offset < 0 || limit < 0 {
            return Err(sqlx::Error::Protocol("negative OFFSET / LIMIT".into()));
        }
        Ok(self.with(|users| {
            let mut sorted = users.clone();
            sorted.sort_by_key(|u| u.id);
            sorted
                .into_iter()
                .skip(usize::try_from(offset).unwrap())
                .take(usize::try_from(limit).unwrap())
                .collect()
        }))
    }

    async fn count(&mut self) -> Result<i64, sqlx::Error> {
        self.record("count".into(), "count")?;
        Ok(self.with(|users| i64::try_from(users.len()).unwrap()))
    }

    async fn exists_by_username(&mut self, username: &str) -> Result<bool, sqlx::Error> {
        self.record(format!("exists_by_username({username})"), "exists_by_username")?;
        Ok(self.with(|users| users.iter().any(|u| u.username == username)))
    }

    async fn exists_by_email(&mut self, email: &str) -> Result<bool, sqlx::Error> {
        self.record(format!("exists_by_email({email})"), "exists_by_email")?;
        Ok(self.with(|users| users.iter().any(|u| u.email == email)))
    }

    async fn insert(&mut self, user: &NewUser) -> Result<i64, sqlx::Error> {
        self.record(format!("insert({})", user.username), "insert")?;
        let mut created = crate::test_support::fixtures::user(&user.username, user.role);
        created.email.clone_from(&user.email);
        created.password.clone_from(&user.password);
        created.enabled = user.enabled;
        created.failed_login_attempts = user.failed_login_attempts;
        Ok(self.add(created))
    }

    async fn update(&mut self, user: &User) -> Result<(), sqlx::Error> {
        self.record(format!("update({})", user.id), "update")?;
        self.with(|users| {
            if let Some(existing) = users.iter_mut().find(|u| u.id == user.id) {
                existing.username.clone_from(&user.username);
                existing.email.clone_from(&user.email);
                existing.role = user.role;
                existing.enabled = user.enabled;
            }
        });
        Ok(())
    }

    async fn delete_by_id(&mut self, id: i64) -> Result<(), sqlx::Error> {
        self.record(format!("delete_by_id({id})"), "delete_by_id")?;
        self.with(|users| users.retain(|u| u.id != id));
        Ok(())
    }

    async fn increment_failed_login_attempts(&mut self, username: &str) -> Result<(), sqlx::Error> {
        self.record(
            format!("increment_failed_login_attempts({username})"),
            "increment_failed_login_attempts",
        )?;
        self.with(|users| {
            users
                .iter_mut()
                .filter(|u| u.username == username)
                .for_each(|u| u.failed_login_attempts += 1);
        });
        Ok(())
    }

    async fn lock_account(&mut self, username: &str, locked_until: NaiveDateTime) -> Result<(), sqlx::Error> {
        self.record(format!("lock_account({username})"), "lock_account")?;
        self.with(|users| {
            users
                .iter_mut()
                .filter(|u| u.username == username)
                .for_each(|u| u.locked_until = Some(locked_until));
        });
        Ok(())
    }

    async fn reset_failed_login_attempts(&mut self, username: &str) -> Result<(), sqlx::Error> {
        self.record(
            format!("reset_failed_login_attempts({username})"),
            "reset_failed_login_attempts",
        )?;
        self.with(|users| {
            users.iter_mut().filter(|u| u.username == username).for_each(|u| {
                u.failed_login_attempts = 0;
                u.locked_until = None;
            });
        });
        Ok(())
    }

    async fn commit(self: Box<Self>) -> Result<(), sqlx::Error> {
        self.record("commit".into(), "commit")
    }
}
