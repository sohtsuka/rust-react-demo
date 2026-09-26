//! 差分テスト: 同じシナリオを Java 版と Rust 版に送り、応答を比べる (MIGRATION_PLAN.md §8 Phase 6)。
//!
//! 環境変数 `COMPAT_JAVA_URL` と `COMPAT_RUST_URL` が両方設定されているときだけ実行する
//! (例: http://localhost:8080 と http://localhost:8081)。両サーバーとも dev プロファイルで、
//! **起動直後の新しい DB** (開発用データのみ) に接続していること (id などがそろう前提)。
//!
//! 比較するもの: ステータス、Content-Type・Allow・セキュリティヘッダー、Set-Cookie (値は伏せる)、本文。
//! 日時・CSRF トークン・セッション ID は値が毎回変わるため正規化してから比べる。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)] // テストコード

use std::collections::HashMap;
use std::time::Duration;

use regex::Regex;

const COMPARED_HEADERS: [&str; 10] = [
    "content-type",
    "allow",
    "x-content-type-options",
    "x-xss-protection",
    "cache-control",
    "pragma",
    "expires",
    "x-frame-options",
    "referrer-policy",
    "strict-transport-security",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Compare {
    /// ステータス・ヘッダー・本文をすべて比べる
    Full,
    /// 本文は code だけ比べる (details の順序・選択が Java 版で不定なもの。既知の差異 D2)
    Code,
}

struct Step {
    actor: &'static str,
    method: &'static str,
    path: String,
    body: Option<String>,
    content_type: Option<&'static str>,
    headers: Vec<(&'static str, &'static str)>,
    csrf: bool,
    compare: Compare,
    wait_after_ms: u64,
}

fn step(actor: &'static str, method: &'static str, path: &str) -> Step {
    Step {
        actor,
        method,
        path: path.to_owned(),
        body: None,
        content_type: None,
        headers: Vec::new(),
        csrf: true,
        compare: Compare::Full,
        wait_after_ms: 0,
    }
}

impl Step {
    fn json(mut self, body: &str) -> Self {
        self.body = Some(body.to_owned());
        self.content_type = Some("application/json");
        self
    }
    fn raw(mut self, body: &str, content_type: Option<&'static str>) -> Self {
        self.body = Some(body.to_owned());
        self.content_type = content_type;
        self
    }
    fn header(mut self, name: &'static str, value: &'static str) -> Self {
        self.headers.push((name, value));
        self
    }
    fn no_csrf(mut self) -> Self {
        self.csrf = false;
        self
    }
    fn code_only(mut self) -> Self {
        self.compare = Compare::Code;
        self
    }
    fn wait(mut self, millis: u64) -> Self {
        self.wait_after_ms = millis;
        self
    }
}

#[derive(Debug, PartialEq)]
struct Observed {
    status: u16,
    headers: Vec<(String, String)>,
    set_cookies: Vec<String>,
    body: String,
}

struct Server {
    base: String,
    /// 利用者 (actor) ごとの Cookie
    jars: HashMap<&'static str, Vec<(String, String)>>,
}

impl Server {
    async fn send(&mut self, client: &reqwest::Client, step: &Step) -> Observed {
        let jar = self.jars.entry(step.actor).or_default();
        let method = reqwest::Method::from_bytes(step.method.as_bytes()).unwrap();
        let mut request = client.request(method, format!("{}{}", self.base, step.path));
        if !jar.is_empty() {
            let cookie = jar
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            request = request.header("Cookie", cookie);
        }
        if step.csrf
            && let Some((_, token)) = jar.iter().find(|(k, _)| k == "XSRF-TOKEN")
        {
            request = request.header("X-XSRF-TOKEN", token.clone());
        }
        if let Some(content_type) = step.content_type {
            request = request.header("Content-Type", content_type);
        }
        for (name, value) in &step.headers {
            request = request.header(*name, *value);
        }
        if let Some(body) = &step.body {
            request = request.body(body.clone());
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let mut headers = Vec::new();
        for name in COMPARED_HEADERS {
            if let Some(value) = response.headers().get(name) {
                let mut value = value.to_str().unwrap().to_owned();
                if name == "allow" {
                    // Java 版の Allow の並び順は起動ごとに変わる (既知の差異 D3) ため、集合として比べる
                    let mut methods: Vec<&str> = value.split(',').collect();
                    methods.sort_unstable();
                    value = methods.join(",");
                }
                headers.push((name.to_owned(), value));
            }
        }
        let mut set_cookies = Vec::new();
        for value in response.headers().get_all("set-cookie") {
            let text = value.to_str().unwrap();
            let (pair, attributes) = text.split_once(';').unwrap_or((text, ""));
            let (name, cookie_value) = pair.split_once('=').unwrap();
            jar.retain(|(k, _)| k != name);
            jar.push((name.to_owned(), cookie_value.to_owned()));
            set_cookies.push(format!("{name}=<value>;{attributes}"));
        }
        let body = normalize(&response.text().await.unwrap());
        Observed {
            status,
            headers,
            set_cookies,
            body,
        }
    }
}

/// 毎回変わる値 (日時) を伏せる
fn normalize(body: &str) -> String {
    let datetime = Regex::new(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2}(\.\d+)?)?Z?").unwrap();
    datetime.replace_all(body, "<datetime>").into_owned()
}

fn code_of(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .map(|v| v["code"].to_string())
        .unwrap_or_default()
}

fn login(actor: &'static str) -> Step {
    step(actor, "POST", "/api/v1/auth/login").json(&format!(r#"{{"username":"{actor}","password":"Password1!"}}"#))
}

fn scenario() -> Vec<Step> {
    let mut steps = vec![
        // --- 未認証 ---
        step("anon", "GET", "/api/v1/auth/me").header("Accept", "*/*"),
        step("anon", "GET", "/api/v1/auth/me").header("Accept", "application/json"),
        step("anon", "GET", "/api/v1/users"),
        step("anon", "POST", "/api/v1/auth/logout").no_csrf(),
        step("anon", "OPTIONS", "/api/v1/auth/login"),
        step("anon", "GET", "/api/v1/auth/login"),
        step("anon", "POST", "/api/v1/auth/login").json("{}").code_only(),
        step("anon", "POST", "/api/v1/auth/login").json(r#"{"username":"admin"}"#),
        step("anon", "POST", "/api/v1/auth/login")
            .json(r#"{"username":"admin"}"#)
            .header("Accept-Language", "en"),
        step("anon", "POST", "/api/v1/auth/login").json("{"),
        step("anon", "POST", "/api/v1/auth/login").json("[1]"),
        step("anon", "POST", "/api/v1/auth/login").raw("{}", Some("text/plain")),
        step("anon", "POST", "/api/v1/auth/login").raw("{}", None),
        step("anon", "POST", "/api/v1/auth/login").json(r#"{"username":"admin","password":"wrong"}"#),
        step("anon", "POST", "/api/v1/auth/login").json(r#"{"username":"nobody","password":"wrong"}"#),
        // --- ADMIN ---
        login("admin"),
        step("admin", "GET", "/api/v1/auth/me"),
        step("admin", "HEAD", "/api/v1/auth/me"),
        step("admin", "PUT", "/api/v1/auth/me"),
        step("admin", "GET", "/api/v1/unknown"),
        step("admin", "GET", "/api/v1/auth/me/"),
        step("admin", "GET", "/api/v1/users"),
        step("admin", "GET", "/api/v1/users?page=1&size=2"),
        step("admin", "GET", "/api/v1/users?page=0"),
        step("admin", "GET", "/api/v1/users?size=0"),
        step("admin", "GET", "/api/v1/users?page=abc"),
        step("admin", "GET", "/api/v1/users?page=%201%202&size=0x2"),
        step("admin", "GET", "/api/v1/users/1"),
        step("admin", "GET", "/api/v1/users/+2"),
        step("admin", "GET", "/api/v1/users/abc"),
        step("admin", "GET", "/api/v1/users/999"),
        step("admin", "PATCH", "/api/v1/users/1"),
        step("admin", "POST", "/api/v1/users")
            .json(r#"{"username":"carol","email":"carol@example.com","password":"Password1!","role":"USER"}"#),
        step("admin", "POST", "/api/v1/users")
            .json(r#"{"username":"carol","email":"carol2@example.com","password":"Password1!","role":"USER"}"#),
        step("admin", "POST", "/api/v1/users")
            .json(r#"{"username":"dave","email":"carol@example.com","password":"Password1!","role":"USER"}"#),
        step("admin", "POST", "/api/v1/users")
            .json(r#"{"username":" ","email":"bad","password":"short","role":null}"#)
            .code_only(),
        step("admin", "POST", "/api/v1/users")
            .json(r#"{"username":"erin","email":"erin@example.com","password":"password1","role":0}"#),
        step("admin", "POST", "/api/v1/users")
            .json(r#"{"username":"frank","email":"frank@example.com","password":"Password1!","role":"GUEST"}"#),
        step("admin", "POST", "/api/v1/users")
            .json(r#"{"username":123,"email":"g@example.com","password":"Password1!","role":" 1 "}"#),
        step("admin", "PUT", "/api/v1/users/4").json(r#"{"role":2,"enabled":"   "}"#),
        step("admin", "PUT", "/api/v1/users/4").json(r#"{"enabled":1,"email":""}"#),
        step("admin", "PUT", "/api/v1/users/4").json(r#"{"username":"admin"}"#),
        step("admin", "PUT", "/api/v1/users/4").json(r#"{"username":"ab"}"#),
        step("admin", "PUT", "/api/v1/users/4").json(r#"{"enabled":"yes"}"#),
        step("admin", "PUT", "/api/v1/users/999").json("{}"),
        step("admin", "DELETE", "/api/v1/users/5"),
        step("admin", "DELETE", "/api/v1/users/5"),
        step("admin", "OPTIONS", "/api/v1/users"),
        step("admin", "OPTIONS", "/api/v1/users/1"),
        step("admin", "OPTIONS", "/api/v1/online-batch-jobs"),
        step("admin", "OPTIONS", "/api/v1/online-batch-jobs/1"),
        step("admin", "OPTIONS", "/api/v1/auth/me"),
        step("admin", "OPTIONS", "/api/v1/unknown"),
        step("admin", "POST", "/api/v1/auth/logout").no_csrf(),
        // --- オンラインバッチ ---
        step("admin", "GET", "/api/v1/online-batch-jobs"),
        step("admin", "POST", "/api/v1/online-batch-jobs")
            .json(r#"{"jobName":"売上CSV取込デモ","totalItems":3,"failureAtItem":null,"processingDelayMs":0}"#)
            .wait(1500),
        step("admin", "GET", "/api/v1/online-batch-jobs/1"),
        step("admin", "POST", "/api/v1/online-batch-jobs")
            .json(r#"{"jobName":"x","totalItems":"2","failureAtItem":2.5,"processingDelayMs":0}"#)
            .wait(1500),
        step("admin", "GET", "/api/v1/online-batch-jobs"),
        step("admin", "GET", "/api/v1/online-batch-jobs/999"),
        step("admin", "GET", "/api/v1/online-batch-jobs/abc"),
        step("admin", "POST", "/api/v1/online-batch-jobs").json(r#"{"jobName":"x","totalItems":2,"failureAtItem":3}"#),
        step("admin", "POST", "/api/v1/online-batch-jobs")
            .json(r#"{"jobName":"","totalItems":0}"#)
            .code_only(),
        step("admin", "POST", "/api/v1/online-batch-jobs").json(r#"{"jobName":"x","totalItems":2147483648}"#),
        step("admin", "POST", "/api/v1/online-batch-jobs").json(r#"{"jobName":"x","totalItems":true}"#),
        // --- MANAGER / USER ---
        login("manager"),
        step("manager", "GET", "/api/v1/users?size=1"),
        step("manager", "POST", "/api/v1/users")
            .json(r#"{"username":"henry","email":"henry@example.com","password":"Password1!","role":"USER"}"#),
        step("manager", "POST", "/api/v1/users")
            .json(r#"{"username":"a"}"#)
            .code_only(),
        step("manager", "DELETE", "/api/v1/users/abc"),
        step("manager", "DELETE", "/api/v1/users/999"),
        login("user1"),
        step("user1", "GET", "/api/v1/users"),
        step("user1", "OPTIONS", "/api/v1/users"),
        step("user1", "GET", "/api/v1/online-batch-jobs"),
    ];
    // --- ロック: 無効化・10 回失敗 ---
    steps.push(step("admin", "PUT", "/api/v1/users/4").json(r#"{"enabled":false}"#));
    steps.push(step("anon", "POST", "/api/v1/auth/login").json(r#"{"username":"carol","password":"Password1!"}"#));
    for _ in 0..10 {
        steps.push(step("anon", "POST", "/api/v1/auth/login").json(r#"{"username":"manager","password":"wrong"}"#));
    }
    steps.push(login("manager"));
    // --- レート制限 (X-Forwarded-For ごと) ---
    for _ in 0..61 {
        steps.push(
            step("anon", "POST", "/api/v1/auth/login")
                .json("{")
                .header("X-Forwarded-For", "198.51.100.77, 10.0.0.1"),
        );
    }
    steps.push(
        step("anon", "POST", "/api/v1/auth/login")
            .json("{")
            .header("X-Forwarded-For", "198.51.100.78"),
    );
    steps
}

#[tokio::test]
async fn java_and_rust_respond_identically() {
    let (Ok(java_url), Ok(rust_url)) = (std::env::var("COMPAT_JAVA_URL"), std::env::var("COMPAT_RUST_URL")) else {
        println!("COMPAT_JAVA_URL / COMPAT_RUST_URL が未設定のためスキップ");
        return;
    };
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let mut java = Server {
        base: java_url,
        jars: HashMap::new(),
    };
    let mut rust = Server {
        base: rust_url,
        jars: HashMap::new(),
    };
    let steps = scenario();
    let mut differences = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let expected = java.send(&client, step).await;
        let actual = rust.send(&client, step).await;
        if step.wait_after_ms > 0 {
            tokio::time::sleep(Duration::from_millis(step.wait_after_ms)).await;
        }
        let same = match step.compare {
            Compare::Full => expected == actual,
            Compare::Code => {
                expected.status == actual.status
                    && expected.headers == actual.headers
                    && expected.set_cookies == actual.set_cookies
                    && code_of(&expected.body) == code_of(&actual.body)
            }
        };
        if !same {
            differences.push(format!(
                "#{index} [{}] {} {} {}\n  java: {expected:?}\n  rust: {actual:?}",
                step.actor,
                step.method,
                step.path,
                step.body.as_deref().unwrap_or("")
            ));
        }
    }
    println!("{} ステップ中 {} 件の差異", steps.len(), differences.len());
    for difference in &differences {
        println!("{difference}");
    }
    assert!(differences.is_empty());
}
