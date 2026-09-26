//! インメモリのセッション (Java 版の Tomcat HttpSession 相当)。
//!
//! Cookie `JSESSIONID` にセッション ID を入れ、アイドル時間が上限を超えたセッションは無効にする。
//! セッションにはログイン時点のユーザーのスナップショットを保存する (Spring Security の SecurityContext 相当)。
//! 未認証の GET で Spring の RequestCache が作る「ユーザーなしのセッション」も表せるよう、ユーザーは Option。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::http::HeaderValue;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::model::entity::User;

pub const SESSION_COOKIE: &str = "JSESSIONID";

/// 期限切れのセッションを掃除する間隔 (Tomcat のバックグラウンド処理相当)
const PURGE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
struct Entry {
    user: Option<User>,
    last_access: Instant,
}

pub struct SessionStore {
    sessions: Mutex<HashMap<String, Entry>>,
    timeout: Duration,
}

impl SessionStore {
    pub fn new(timeout: Duration) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            timeout,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        // 保持中に panic しても HashMap の整合性は崩れないため、毒化は無視する
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 新しいセッションを作り、その ID を返す。
    pub fn create(&self, user: Option<User>) -> String {
        let id = new_session_id();
        let entry = Entry {
            user,
            last_access: Instant::now(),
        };
        self.lock().insert(id.clone(), entry);
        id
    }

    /// 有効なセッションならユーザー (ユーザーなしのセッションは `Some(None)`) を返し、最終アクセス時刻を更新する。
    /// 存在しない・期限切れなら `None` (期限切れのものは削除する)。
    pub fn get(&self, id: &str) -> Option<Option<User>> {
        let mut sessions = self.lock();
        let now = Instant::now();
        let entry = sessions.get_mut(id)?;
        if now.duration_since(entry.last_access) > self.timeout {
            sessions.remove(id);
            return None;
        }
        entry.last_access = now;
        Some(entry.user.clone())
    }

    /// セッションを破棄する (`HttpSession#invalidate`)。
    pub fn invalidate(&self, id: &str) {
        self.lock().remove(id);
    }

    /// 期限切れのセッションを削除し、削除した数を返す。
    pub fn purge_expired(&self) -> usize {
        let mut sessions = self.lock();
        let now = Instant::now();
        let before = sessions.len();
        sessions.retain(|_, entry| now.duration_since(entry.last_access) <= self.timeout);
        before - sessions.len()
    }

    /// `shutdown` がキャンセルされるまで、定期的に期限切れのセッションを削除する。
    pub fn spawn_purge_task(self: &Arc<Self>, shutdown: CancellationToken) -> tokio::task::JoinHandle<()> {
        let store = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(PURGE_INTERVAL);
            loop {
                tokio::select! {
                    () = shutdown.cancelled() => break,
                    _ = interval.tick() => {
                        store.purge_expired();
                    }
                }
            }
        })
    }
}

/// Tomcat と同じ形式 (16 バイトの乱数を大文字 16 進 32 桁) のセッション ID。
fn new_session_id() -> String {
    rand::random::<[u8; 16]>().iter().map(|b| format!("{b:02X}")).collect()
}

/// セッション Cookie の Set-Cookie 値 (Tomcat の属性順: Path, Secure, HttpOnly, SameSite)。
#[allow(clippy::expect_used)] // セッション ID は 16 進数字のみなので必ずヘッダー値として有効
pub fn session_cookie(id: &str, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}={id}; Path=/{secure}; HttpOnly; SameSite=Lax"
    ))
    .expect("セッション Cookie")
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::model::enums::UserRole;

    fn user() -> User {
        let at = NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        User {
            id: 1,
            username: "admin".into(),
            email: "admin@example.com".into(),
            password: "x".into(),
            role: UserRole::Admin,
            enabled: true,
            failed_login_attempts: 0,
            locked_until: None,
            created_at: at,
            updated_at: at,
        }
    }

    #[test]
    fn session_id_looks_like_tomcat() {
        let id = new_session_id();
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c)));
        assert_ne!(new_session_id(), id);
    }

    #[test]
    fn session_cookie_attributes() {
        assert_eq!(
            session_cookie("ABC", false),
            "JSESSIONID=ABC; Path=/; HttpOnly; SameSite=Lax"
        );
        assert_eq!(
            session_cookie("ABC", true),
            "JSESSIONID=ABC; Path=/; Secure; HttpOnly; SameSite=Lax"
        );
    }

    #[tokio::test]
    async fn create_get_and_invalidate() {
        let store = SessionStore::new(Duration::from_secs(1800));
        let with_user = store.create(Some(user()));
        let anonymous = store.create(None);
        assert_eq!(store.get(&with_user), Some(Some(user())));
        assert_eq!(store.get(&anonymous), Some(None));
        assert_eq!(store.get("unknown"), None);
        store.invalidate(&with_user);
        assert_eq!(store.get(&with_user), None);
    }

    #[tokio::test(start_paused = true)]
    async fn idle_timeout_expires_and_access_extends() {
        let store = SessionStore::new(Duration::from_secs(1800));
        let id = store.create(Some(user()));
        tokio::time::advance(Duration::from_secs(1800)).await;
        // ちょうど上限まではまだ有効で、アクセスで延長される
        assert!(store.get(&id).is_some());
        tokio::time::advance(Duration::from_secs(1800)).await;
        assert!(store.get(&id).is_some());
        tokio::time::advance(Duration::from_secs(1801)).await;
        assert_eq!(store.get(&id), None);
        // 期限切れを検出したら削除済み
        assert_eq!(store.purge_expired(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn purge_removes_only_expired_sessions() {
        let store = SessionStore::new(Duration::from_secs(10));
        let old = store.create(None);
        tokio::time::advance(Duration::from_secs(6)).await;
        let fresh = store.create(None);
        tokio::time::advance(Duration::from_secs(6)).await;
        assert_eq!(store.purge_expired(), 1);
        assert_eq!(store.get(&old), None);
        assert!(store.get(&fresh).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn purge_task_runs_until_shutdown() {
        let store = Arc::new(SessionStore::new(Duration::from_secs(10)));
        let id = store.create(None);
        let shutdown = CancellationToken::new();
        let task = store.spawn_purge_task(shutdown.clone());
        tokio::time::sleep(Duration::from_secs(75)).await;
        // タスクが期限切れのセッションを削除している (get では削除せずに確認する)
        assert!(!store.lock().contains_key(&id));
        shutdown.cancel();
        task.await.unwrap();
    }

    #[test]
    fn poisoned_lock_is_recovered() {
        let store = Arc::new(SessionStore::new(Duration::from_secs(10)));
        let poison = Arc::clone(&store);
        let _ = std::thread::spawn(move || {
            let _guard = poison.sessions.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(store.sessions.is_poisoned());
        assert_eq!(store.purge_expired(), 0);
    }
}
