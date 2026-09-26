//! ログイン API のレート制限 (Java 版 `RateLimitInterceptor` + Bucket4j 相当)。
//!
//! IP アドレスごとに 1 分あたり 60 リクエスト。60 回分まで連続で受け付け、1 秒に 1 回分ずつ回復する
//! (Bucket4j の greedy refill と同じ)。IP は X-Forwarded-For の先頭要素を無条件に信用する (Java 版と同じ)。
//! 記録する IP の数に上限は無い (Java 版と同じ)。

use std::net::SocketAddr;
use std::num::NonZeroU32;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use governor::clock::{Clock, DefaultClock};
use governor::middleware::NoOpMiddleware;
use governor::state::keyed::DefaultKeyedStateStore;
use governor::{Quota, RateLimiter};

use crate::exception::{ErrorCode, json_error_with_charset};
use crate::model::dto::error_response::ErrorResponse;
use crate::state::AppState;
use crate::util::client_addr::remote_addr;

#[allow(clippy::expect_used)] // コンパイル時に評価される定数
const MAX_REQUESTS_PER_MINUTE: NonZeroU32 = NonZeroU32::new(60).expect("60 は 0 でない");

pub struct LoginRateLimiter<C: Clock = DefaultClock> {
    limiter: RateLimiter<String, DefaultKeyedStateStore<String>, C, NoOpMiddleware<C::Instant>>,
}

impl LoginRateLimiter {
    pub fn new() -> Self {
        Self::with_clock(DefaultClock::default())
    }
}

impl Default for LoginRateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: Clock> LoginRateLimiter<C> {
    pub fn with_clock(clock: C) -> Self {
        Self {
            limiter: RateLimiter::dashmap_with_clock(Quota::per_minute(MAX_REQUESTS_PER_MINUTE), clock),
        }
    }

    /// 1 回分を消費できれば true。
    pub fn try_acquire(&self, client_ip: &str) -> bool {
        self.limiter.check_key(&client_ip.to_owned()).is_ok()
    }
}

/// クライアントの IP。X-Forwarded-For があればその先頭要素、無ければ (空白だけでも) 接続元アドレス。
pub fn client_ip(headers: &HeaderMap, remote: Option<SocketAddr>) -> String {
    let forwarded = headers
        .get("X-Forwarded-For")
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
        .filter(|value| !value.trim().is_empty());
    match forwarded {
        Some(value) => value.split(',').next().unwrap_or_default().trim().to_owned(),
        None => remote.map(|addr| addr.ip().to_string()).unwrap_or_default(),
    }
}

/// レート制限のミドルウェア。ログインのルートにだけ付ける。
pub async fn rate_limit(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let (request, remote) = remote_addr(request).await;
    if state.rate_limiter.try_acquire(&client_ip(request.headers(), remote)) {
        return next.run(request).await;
    }
    json_error_with_charset(
        StatusCode::TOO_MANY_REQUESTS,
        &ErrorResponse::of(
            ErrorCode::RateLimitExceeded.code(),
            ErrorCode::RateLimitExceeded.message(),
        ),
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::http::HeaderValue;
    use governor::clock::FakeRelativeClock;

    use super::*;

    #[test]
    fn allows_60_requests_then_refills_one_per_second() {
        let clock = FakeRelativeClock::default();
        let limiter = LoginRateLimiter::with_clock(clock.clone());
        for _ in 0..60 {
            assert!(limiter.try_acquire("10.0.0.2"));
        }
        assert!(!limiter.try_acquire("10.0.0.2"));
        // 別の IP は独立
        assert!(limiter.try_acquire("10.0.0.3"));
        clock.advance(Duration::from_secs(1));
        assert!(limiter.try_acquire("10.0.0.2"));
        assert!(!limiter.try_acquire("10.0.0.2"));
        clock.advance(Duration::from_secs(60));
        for _ in 0..60 {
            assert!(limiter.try_acquire("10.0.0.2"));
        }
        assert!(!limiter.try_acquire("10.0.0.2"));
    }

    #[test]
    fn default_limiter_uses_real_clock() {
        let limiter = LoginRateLimiter::default();
        assert!(limiter.try_acquire("10.0.0.1"));
    }

    #[test]
    fn client_ip_prefers_first_forwarded_address() {
        let remote: SocketAddr = "192.168.1.100:5000".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(client_ip(&headers, Some(remote)), "192.168.1.100");
        assert_eq!(client_ip(&headers, None), "");
        headers.insert("X-Forwarded-For", HeaderValue::from_static("203.0.113.1, 203.0.113.2"));
        assert_eq!(client_ip(&headers, Some(remote)), "203.0.113.1");
        headers.insert("X-Forwarded-For", HeaderValue::from_static("   "));
        assert_eq!(client_ip(&headers, Some(remote)), "192.168.1.100");
        headers.insert("X-Forwarded-For", HeaderValue::from_static(" , 203.0.113.9"));
        assert_eq!(client_ip(&headers, Some(remote)), "");
    }

    #[tokio::test]
    async fn middleware_returns_429_after_limit() {
        use axum::Router;
        use axum::body::{Body, to_bytes};
        use axum::extract::connect_info::MockConnectInfo;
        use axum::http::{Request, header};
        use axum::routing::post;
        use tower::ServiceExt;

        let state = crate::test_support::lazy_state();
        let app = Router::new()
            .route("/api/v1/auth/login", post(|| async { "ok" }))
            .route_layer(axum::middleware::from_fn_with_state(state.clone(), rate_limit))
            .with_state(state)
            .layer(MockConnectInfo(SocketAddr::from(([10, 0, 0, 9], 1234))));
        let send = |app: Router| async move {
            app.oneshot(Request::post("/api/v1/auth/login").body(Body::empty()).unwrap())
                .await
                .unwrap()
        };
        for _ in 0..60 {
            assert_eq!(send(app.clone()).await.status(), StatusCode::OK);
        }
        let limited = send(app).await;
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            limited.headers()[header::CONTENT_TYPE],
            "application/json;charset=UTF-8"
        );
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(limited.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(body["code"], "RATE_LIMIT_EXCEEDED");
        assert_eq!(
            body["message"],
            "リクエストが多すぎます。しばらく待ってから再試行してください"
        );
    }
}
