//! API の通しテスト (PostgreSQL + 開発用データ、HTTP のルーティングからセキュリティまで含む)。

#![allow(clippy::unwrap_used, clippy::expect_used)] // テストコード

mod common;

use std::net::SocketAddr;

use app::config::AppConfig;
use app::state::AppState;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Method, Request, header};
use serde_json::Value;
use tower::ServiceExt;

struct Client {
    router: Router,
    cookie: String,
}

impl Client {
    async fn call(&mut self, method: Method, uri: &str, body: Option<&str>) -> (u16, Value) {
        let mut request = Request::builder().method(method).uri(uri);
        if !self.cookie.is_empty() {
            request = request.header(header::COOKIE, self.cookie.clone());
        }
        if let Some(token) = self.cookie.split("; ").find_map(|c| c.strip_prefix("XSRF-TOKEN=")) {
            request = request.header("X-XSRF-TOKEN", token.to_owned());
        }
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let request = request
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_owned())))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        // ブラウザと同じく Set-Cookie を覚える
        for value in response.headers().get_all(header::SET_COOKIE) {
            let pair = value.to_str().unwrap().split(';').next().unwrap().to_owned();
            let name = pair.split('=').next().unwrap().to_owned();
            let mut cookies: Vec<String> = self
                .cookie
                .split("; ")
                .filter(|c| !c.is_empty() && !c.starts_with(&format!("{name}=")))
                .map(str::to_owned)
                .collect();
            cookies.push(pair);
            self.cookie = cookies.join("; ");
        }
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

async fn client() -> (common::TestDb, AppState, Client) {
    let (db, pool) = common::migrated_pool().await;
    app::db::migrate(&pool, true).await.unwrap();
    let config = AppConfig::load(|name| (name == "APP_PROFILE").then(|| "dev".to_owned()), None).unwrap();
    let state = AppState::new(config, pool);
    let router = app::build_app(state.clone()).layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
    (
        db,
        state,
        Client {
            router,
            cookie: String::new(),
        },
    )
}

#[tokio::test]
async fn browser_like_flow_for_admin() {
    let (_db, _state, mut client) = client().await;
    // アプリ起動時の /me は 401 (XSRF-TOKEN と JSESSIONID を受け取る)
    let (status, _) = client.call(Method::GET, "/api/v1/auth/me", None).await;
    assert_eq!(status, 401);
    assert!(client.cookie.contains("XSRF-TOKEN=") && client.cookie.contains("JSESSIONID="));

    let (status, body) = client
        .call(
            Method::POST,
            "/api/v1/auth/login",
            Some(r#"{"username":"admin","password":"Password1!"}"#),
        )
        .await;
    assert_eq!((status, body["data"]["role"].as_str()), (200, Some("ADMIN")));

    let (status, body) = client.call(Method::GET, "/api/v1/users?page=1&size=20", None).await;
    assert_eq!((status, body["pagination"]["totalElements"].as_i64()), (200, Some(3)));

    let (status, body) = client
        .call(
            Method::POST,
            "/api/v1/users",
            Some(r#"{"username":"carol","email":"carol@example.com","password":"Password1!","role":"USER"}"#),
        )
        .await;
    assert_eq!(status, 201);
    let id = body["data"]["id"].as_i64().unwrap();

    let (status, body) = client
        .call(
            Method::PUT,
            &format!("/api/v1/users/{id}"),
            Some(r#"{"role":"MANAGER"}"#),
        )
        .await;
    assert_eq!((status, body["data"]["role"].as_str()), (200, Some("MANAGER")));
    let (status, _) = client.call(Method::DELETE, &format!("/api/v1/users/{id}"), None).await;
    assert_eq!(status, 204);

    let (status, _) = client.call(Method::POST, "/api/v1/auth/logout", None).await;
    assert_eq!(status, 204);
    let (status, _) = client.call(Method::GET, "/api/v1/auth/me", None).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn user_role_runs_online_batch() {
    let (_db, state, mut client) = client().await;
    client
        .call(
            Method::POST,
            "/api/v1/auth/login",
            Some(r#"{"username":"user1","password":"Password1!"}"#),
        )
        .await;
    let (status, _) = client.call(Method::GET, "/api/v1/users", None).await;
    assert_eq!(status, 403);

    let (status, body) = client
        .call(
            Method::POST,
            "/api/v1/online-batch-jobs",
            Some(r#"{"jobName":"売上CSV取込デモ","totalItems":2,"failureAtItem":2,"processingDelayMs":0}"#),
        )
        .await;
    assert_eq!(status, 201);
    let id = body["data"]["id"].as_i64().unwrap();
    let mut job = Value::Null;
    for _ in 0..100 {
        job = client
            .call(Method::GET, &format!("/api/v1/online-batch-jobs/{id}"), None)
            .await
            .1;
        if job["data"]["status"] == "FAILED" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(job["data"]["status"], "FAILED");
    assert_eq!(job["data"]["processedItems"], 2);
    let (_, list) = client.call(Method::GET, "/api/v1/online-batch-jobs", None).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    state.batch_service.shutdown().await;
}

#[tokio::test]
async fn wrong_passwords_lock_the_account() {
    let (_db, _state, mut client) = client().await;
    for _ in 0..10 {
        let (status, body) = client
            .call(
                Method::POST,
                "/api/v1/auth/login",
                Some(r#"{"username":"manager","password":"wrong"}"#),
            )
            .await;
        assert_eq!((status, body["code"].as_str()), (401, Some("INVALID_CREDENTIALS")));
    }
    let (status, body) = client
        .call(
            Method::POST,
            "/api/v1/auth/login",
            Some(r#"{"username":"manager","password":"Password1!"}"#),
        )
        .await;
    assert_eq!((status, body["code"].as_str()), (401, Some("ACCOUNT_LOCKED")));
}
