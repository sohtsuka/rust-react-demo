//! ログイン API のレート制限の判定 (Java 版 `RateLimitInterceptor` の Bucket4j 部分)。
//! ミドルウェアは `web::rate_limit`。
//!
//! IP アドレスごとに 1 分あたり 60 リクエスト。60 回分まで連続で受け付け、1 秒に 1 回分ずつ回復する
//! (Bucket4j の greedy refill と同じ)。IP は X-Forwarded-For の先頭要素を無条件に信用する (Java 版と同じ)。
//! 記録する IP の数に上限は無い (Java 版と同じ)。

use std::net::SocketAddr;
use std::num::NonZeroU32;

use axum::http::HeaderMap;
use governor::clock::{Clock, DefaultClock};
use governor::middleware::NoOpMiddleware;
use governor::state::keyed::DefaultKeyedStateStore;
use governor::{Quota, RateLimiter};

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
}
