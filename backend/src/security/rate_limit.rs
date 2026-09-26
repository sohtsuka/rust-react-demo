//! ログイン API のレート制限の判定 (Java 版 `RateLimitInterceptor` の Bucket4j 部分)。
//! ミドルウェアは `web::rate_limit`。
//!
//! IP アドレスごとに 1 分あたり 60 リクエスト。60 回分まで連続で受け付け、1 秒に 1 回分ずつ回復する
//! (Bucket4j の greedy refill と同じ)。IP の決め方は `client_ip` を参照 (Java 版と同じ)。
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

/// レート制限のキーにするクライアントの IP。
///
/// 信頼できるプロキシが N 段あるとき、X-Forwarded-For の右から N 番目が本来のクライアントになる
/// (各プロキシが自分の受信元を右に追記していくため)。攻撃者が前方に足した値はその左側に残るので
/// 無視される。`trusted_proxy_count` が 0 のとき、段数が足りないとき、選んだ要素が空のときは
/// X-Forwarded-For を信用せず接続元アドレスを使う。
pub fn client_ip(headers: &HeaderMap, remote: Option<SocketAddr>, trusted_proxy_count: usize) -> String {
    let remote_ip = || remote.map(|addr| addr.ip().to_string()).unwrap_or_default();
    if trusted_proxy_count == 0 {
        return remote_ip();
    }
    let forwarded = headers
        .get("X-Forwarded-For")
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
        .filter(|value| !value.trim().is_empty());
    let Some(value) = forwarded else {
        return remote_ip();
    };
    let entries: Vec<&str> = value.split(',').collect();
    let Some(index) = entries.len().checked_sub(trusted_proxy_count) else {
        return remote_ip();
    };
    match entries[index].trim() {
        "" => remote_ip(),
        client_ip => client_ip.to_owned(),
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
    fn client_ip_ignores_forwarded_header_without_trusted_proxy() {
        let remote: SocketAddr = "192.168.1.100:5000".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(client_ip(&headers, Some(remote), 0), "192.168.1.100");
        assert_eq!(client_ip(&headers, None, 0), "");
        // 攻撃者が付けた X-Forwarded-For は無視され、接続元のままなのでキーを分散できない
        headers.insert("X-Forwarded-For", HeaderValue::from_static("203.0.113.1"));
        assert_eq!(client_ip(&headers, Some(remote), 0), "192.168.1.100");
    }

    #[test]
    fn client_ip_takes_nth_entry_from_right_when_proxied() {
        let remote: SocketAddr = "192.168.1.100:5000".parse().unwrap();
        let mut headers = HeaderMap::new();
        // 1 段: 右から 1 番目 (プロキシが追記した本物)。前方の偽装値は無視される
        headers.insert("X-Forwarded-For", HeaderValue::from_static("10.9.9.9, 203.0.113.9"));
        assert_eq!(client_ip(&headers, Some(remote), 1), "203.0.113.9");
        // 2 段: 右から 2 番目
        headers.insert(
            "X-Forwarded-For",
            HeaderValue::from_static("10.9.9.9, 203.0.113.5, 192.168.10.1"),
        );
        assert_eq!(client_ip(&headers, Some(remote), 2), "203.0.113.5");
        assert_eq!(client_ip(&headers, Some(remote), 1), "192.168.10.1");
    }

    #[test]
    fn client_ip_falls_back_to_remote_when_forwarded_is_unusable() {
        let remote: SocketAddr = "192.168.1.100:5000".parse().unwrap();
        let mut headers = HeaderMap::new();
        // ヘッダーが無い
        assert_eq!(client_ip(&headers, Some(remote), 1), "192.168.1.100");
        // 空白だけ
        headers.insert("X-Forwarded-For", HeaderValue::from_static("   "));
        assert_eq!(client_ip(&headers, Some(remote), 1), "192.168.1.100");
        // 段数が足りない (1 要素しかないのに 2 段を期待)
        headers.insert("X-Forwarded-For", HeaderValue::from_static("203.0.113.1"));
        assert_eq!(client_ip(&headers, Some(remote), 2), "192.168.1.100");
        // 選んだ要素が空
        headers.insert("X-Forwarded-For", HeaderValue::from_static(" , 203.0.113.9"));
        assert_eq!(client_ip(&headers, Some(remote), 2), "192.168.1.100");
        // 接続元も無い場合は空文字
        assert_eq!(client_ip(&headers, None, 2), "");
    }
}
