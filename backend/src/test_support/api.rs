//! Controller のテスト用: 偽物の Repository を組み込んだアプリにリクエストを送る。

use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use tower::ServiceExt;

use crate::model::entity::User;
use crate::model::enums::UserRole;
use crate::security::password::PasswordEncoder;
use crate::state::AppState;
use crate::test_support::fake_batch_repository::FakeBatchRepository;
use crate::test_support::fake_user_store::FakeUserStore;
use crate::test_support::{fixtures, lazy_pool, test_config};

pub const PASSWORD: &str = "Password1!";

/// "Password1!" を test プロファイルのペッパーでハッシュ化した値 (計算に時間がかかるので 1 度だけ)
fn encoded_password() -> String {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| PasswordEncoder::new(test_config().pepper).encode(PASSWORD))
        .clone()
}

pub struct TestApp {
    pub state: AppState,
    pub store: FakeUserStore,
    pub batches: FakeBatchRepository,
    router: Router,
}

pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
}

impl TestResponse {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap()
    }

    pub fn set_cookies(&self) -> Vec<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().to_owned())
            .collect()
    }

    pub fn content_type(&self) -> Option<&str> {
        self.headers.get(header::CONTENT_TYPE).map(|v| v.to_str().unwrap())
    }
}

impl TestApp {
    /// admin (ADMIN) / manager (MANAGER) / user1 (USER)、パスワードはすべて "Password1!"
    pub fn new() -> Self {
        let user = |name: &str, role| User {
            password: encoded_password(),
            ..fixtures::user(name, role)
        };
        let store = FakeUserStore::with_users(vec![
            user("admin", UserRole::Admin),
            user("manager", UserRole::Manager),
            user("user1", UserRole::User),
        ]);
        let batches = FakeBatchRepository::default();
        let mut config = test_config();
        // Java 版を観察した dev プロファイルと同じく、セッション Cookie に Secure を付けない
        config.session.cookie_secure = false;
        let pool = lazy_pool(&config);
        let state = AppState::with_repositories(config, pool, Arc::new(store.clone()), Arc::new(batches.clone()));
        let router = crate::build_app(state.clone()).layer(MockConnectInfo(SocketAddr::from(([10, 0, 0, 1], 5000))));
        Self {
            state,
            store,
            batches,
            router,
        }
    }

    /// ログイン済みのセッションを直接作り、Cookie ヘッダーの値 (CSRF トークンは "tok") を返す
    pub fn login_cookie(&self, username: &str) -> String {
        let user = self.store.user(username).unwrap();
        let id = self.state.sessions.create(Some(user));
        format!("JSESSIONID={id}; XSRF-TOKEN=tok")
    }

    /// リクエストを送る。cookie を渡すと CSRF ヘッダー (tok) も付ける。body があれば JSON として送る。
    pub async fn send(&self, method: Method, uri: &str, cookie: Option<&str>, body: Option<&str>) -> TestResponse {
        self.send_with(method, uri, cookie, body, &[]).await
    }

    pub async fn send_with(
        &self,
        method: Method,
        uri: &str,
        cookie: Option<&str>,
        body: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> TestResponse {
        let mut request = Request::builder().method(method).uri(uri);
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie).header("X-XSRF-TOKEN", "tok");
        }
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        for (name, value) in extra_headers {
            request = request.header(*name, *value);
        }
        let request = request
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_owned())))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        TestResponse {
            status,
            headers,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }
}
