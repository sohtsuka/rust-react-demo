# Spring Boot → Rust 移行計画

`spring-react-demo/backend`（Java 25 / Spring Boot 4 / MyBatis）を Rust で書き直し、`rust-react-demo/` に React フロントエンドと合わせた独立リポジトリとして構成するための計画。

- 作成日: 2026-09-26
- 進捗: Phase 0〜7 完了（2026-09-26）。残りは GitHub 上での CI の確認とブランチ保護の設定（リポジトリの push 後）
- 移行元: `spring-react-demo/`（backend 約 2,000 行、テスト 16 クラス）
- 移行先: `rust-react-demo/`

---

## 1. 決定事項（ユーザー確認済み）

| 項目 | 決定 |
|---|---|
| Web フレームワーク | **axum**（tokio / tower エコシステム） |
| DB アクセス | **sqlx**（生 SQL。MyBatis XML の SQL をほぼそのまま流用） |
| 互換性レベル | **完全互換**: API パス、JSON 形式、ステータスコード、エラーコード/メッセージ、Cookie 名（`JSESSIONID` / `XSRF-TOKEN`）、DB スキーマ、パスワードハッシュ形式を維持する。フロントエンドは無改修で動かす。**既存の不具合や癖も再現する**（§6.3） |
| フロントエンド | `spring-react-demo/frontend` を `rust-react-demo/frontend` に**コピー**（無改修） |
| マイグレーション | **sqlx migrate**。Rust 版は**別 DB**（スキーマは同一）で動かす |
| Flyway `repair()` 相当 | **移植しない**。チェックサムが一致しなければ起動失敗とし、dev では `sqlx database reset` で作り直す手順を README に書く |
| セッション格納先 | **インメモリ**（現行と同じ。再起動でセッションは消える） |
| カバレッジ基準 | **stable の cargo-llvm-cov で行カバレッジ 100%・リージョンカバレッジ 100% を強制**。分岐カバレッジは参考値 |
| バリデーションメッセージ | Hibernate Validator と同じ文言を **Accept-Language で日本語/英語に切り替え**（§6.2.6） |
| レイヤー強制（ArchUnit 相当） | **単一 crate＋依存検査テスト**。axum / Rust の Web アプリでは単一 crate（lib + bin）をモジュールでレイヤー分けする構成が一般的で、レイヤーごとの crate 分割は確立した標準とまでは言えないため |
| 静的解析 | `cargo clippy -D warnings`＋pedantic から選んだ lint だけ追加。依存検査は `cargo deny`／`cargo audit` |
| 開発環境・CI | **Nix flake** と **GitHub Actions** を計画に含める（devcontainer とコンテナイメージは対象外） |

## 2. 計画作成時に決めた事項（見直し可）

ユーザー判断ではなく、計画作成時に決めた技術的な事項。変更したい場合は実装前に指摘してください。

1. **セッションと CSRF は自前のミドルウェアで実装する。** `tower-sessions` はアイドルタイムアウトを使うと Cookie に `Max-Age` が付き、現行（Tomcat のセッション Cookie には期限なし）と一致しない。CSRF も Spring の `CookieCsrfTokenRepository` と同じ方式のクレートがない。どちらも 100〜200 行程度で済む
2. **セッション ID の値の形式は互換対象外**（Tomcat は大文字 16 進 32 桁）。クライアントからは中身の見えないトークンなので、128 bit 以上の乱数であれば形式は問わない
3. **Rust 版 DB のホストポートは 5433** にする（`compose.yaml` で設定）。Java 版（5432）と同時に起動して差分テスト（§8.3）を回すため。アプリのポートは互換性のため 8080 のままとし、差分テストのときだけ `SERVER_PORT=8081` で起動する
4. **設定は TOML ファイルをプロファイルごとに重ね、環境変数で上書きする方式**（`config/application.toml` → `application-{profile}.toml` → 環境変数）。TOML はバイナリに埋め込む（Java 版がクラスパスの yml を読むのと同様に、カレントディレクトリに依存しない）。プロファイルは `APP_PROFILE`（`dev` / `test` / 未指定＝本番）で指定し、Spring と同様に未知のプロファイル名は共通設定のみとして扱う
5. **`DB_URL` は `postgres://...` 形式のみ受け付ける**（`jdbc:` 付きの形式との互換は不要。ユーザー確認済み）。`DB_USERNAME` / `DB_PASSWORD` は別途接続オプションに設定する
6. **Accept-Language が無いか、日本語・英語以外のとき**は `APP_DEFAULT_LOCALE` の文言を使う。**未設定の場合の既定値はシステムロケール**にする（ユーザー確認済み）。JVM の既定ロケールへフォールバックする現行の動作に相当する
   - システムロケールは `sys-locale` クレートで取得する（Unix では `LC_ALL` → `LC_MESSAGES` → `LANG` の順。JVM と同じ情報源）
   - 取得値の言語部分が `ja` なら日本語、それ以外（`en`、`C` / `POSIX`、未設定、取得失敗を含む）は英語にする。JVM も `LANG=C` のときは英語になる
   - 差: システムロケールが日英以外（例: `de_DE`）のとき、Java は Hibernate のドイツ語メッセージを返すが、Rust 版は日英しか持たないため英語になる（Hibernate の基底バンドルが英語なので、それに相当する）
   - コンテナ環境では `LANG` が未設定のことが多いため、日本語にしたい場合は `APP_DEFAULT_LOCALE=ja` を明示するよう README に書く
7. **DB テストは testcontainers-rs を使う**（現行の Testcontainers と同様に、外部 DB なしで `cargo test` が通るようにする）。Podman では `DOCKER_HOST` にソケットのパスを設定する
8. **Nix の Rust ツールチェーンは rust-overlay で `rust-toolchain.toml` から作る。** cargo-llvm-cov が必要とする `llvm-tools-preview` を入れるため
9. **ArchUnit の Rule 4〜6（`@Mapper` / `service.impl` / `@Service`）は Spring 固有の規則なので自動検査には移さない**。「trait と `*Impl` の命名規約」として AGENTS.md に書く。Rule 1・2・3・7 は検査テストに移す（§7.3）
10. **差分テストで見つかった、事前に分かっていなかった Java 版との差異は、実装者の判断で片付けない。** 再現するか許容するかをその都度ユーザーに確認する

---

## 3. 目標構成

### 3.1 ディレクトリ構成

```
rust-react-demo/
├── MIGRATION_PLAN.md          本書
├── AGENTS.md                  Rust 向けに書き直す
├── webapp-spec.md             Rust 向けに改訂（§9）
├── compose.yaml               PostgreSQL 18.7（ホストポート 5433）
├── flake.nix / flake.lock     Rust ツールチェーン + Node 26 + pnpm 12 + PostgreSQL 18
├── renovate.json              cargo マネージャーを有効化
├── .github/workflows/
│   ├── backend.yaml           新規作成（Rust）
│   ├── frontend.yaml          コピー
│   ├── codeql.yml             言語を rust / javascript-typescript に変更（CodeQL の Rust 対応状況を確認のうえ）
│   └── renovate.yaml          コピー
├── frontend/                  コピー（node_modules, dist, coverage, playwright-report, test-results は除外）
└── backend/
    ├── Cargo.toml / Cargo.lock
    ├── rust-toolchain.toml    最新 stable に固定
    ├── rustfmt.toml / clippy.toml / deny.toml
    ├── .sqlx/                 オフラインモード用のクエリメタデータ（cargo sqlx prepare）
    ├── config/                application.toml, application-dev.toml, application-test.toml
    ├── migrations/            1_create_users_table.sql, 2_add_index_users_email.sql,
    │                          3_create_online_batch_jobs_table.sql（SQL は現行と同一）
    ├── testdata/              100_dev_testdata.sql（dev プロファイル時のみ適用）
    ├── src/
    │   ├── main.rs            起動のみ（カバレッジ対象外にできるよう最小限にする）
    │   ├── lib.rs             build_app(state) -> Router などの公開 API
    │   ├── app.rs             ルーター組み立て・ミドルウェアの順序
    │   ├── config.rs          設定の読み込み
    │   ├── db.rs              プール作成・マイグレーション・タイムゾーン設定
    │   ├── controller/        auth.rs, user.rs, online_batch.rs
    │   ├── service/           user_service.rs, online_batch_service.rs（trait + *Impl）
    │   ├── repository/        user_repository.rs, online_batch_job_repository.rs（trait + Pg*）
    │   ├── model/{entity,dto,enums}/
    │   ├── security/          password.rs, session.rs, csrf.rs, auth.rs, headers.rs
    │   ├── exception/         error_code.rs, app_error.rs（IntoResponse）
    │   ├── util/              rate_limit.rs, request_logging.rs, json_time.rs, validation/
    │   └── bin/hash_password.rs
    └── tests/                 結合テスト（§7）
```

### 3.2 主要クレート

| 用途 | クレート | Java 側の対応物 |
|---|---|---|
| 非同期ランタイム | tokio, tokio-util（CancellationToken, TaskTracker） | 仮想スレッド Executor |
| Web | axum 0.8, tower, tower-http（trace） | Spring MVC |
| DB | sqlx（postgres, runtime-tokio, tls-rustls, time, migrate, macros） | MyBatis + HikariCP + Flyway |
| JSON | serde, serde_json | Jackson |
| 日時 | time, iana-time-zone | java.time |
| バリデーション | 自前実装（`util::validation`）＋ regex, stringprep, idna（Email の IDN 判定） | Hibernate Validator |
| リクエスト本文の読み取り | 自前実装（`util::jackson`。serde_json の RawValue で「キー → 生の値」に読み、項目ごとに Jackson 互換で変換） | Jackson |
| パスワード | argon2, password-hash, rand, base64 | Bouncy Castle / Argon2PasswordEncoder |
| レート制限 | governor（キー付きレートリミッター） | Bucket4j |
| セッション / CSRF / 認証 | 自前実装（`security` モジュール）＋ uuid（CSRF トークン）, subtle（定数時間比較）, form_urlencoded（`_csrf` パラメーター） | Tomcat HttpSession / Spring Security |
| エラー | thiserror（ライブラリ部）, anyhow（main のみ） | — |
| 設定 | toml（層の重ね合わせは自前） | application.yml |
| ログ | tracing, tracing-subscriber | SLF4J + Logback |
| テスト | 手書きの偽物（`src/test_support/` の FakeUserStore / FakeBatchRepository。失敗の注入と呼び出し記録ができる）, testcontainers-modules（postgres。testcontainers 本体はこの再エクスポートを使う）, tower（ServiceExt::oneshot）, http-body-util, reqwest（差分テスト）, syn（アーキテクチャテスト） | JUnit / Mockito / MockMvc / Testcontainers / ArchUnit |

### 3.3 Java → Rust 対応表

| Java | Rust |
|---|---|
| `Application` | `main.rs` |
| `config/FlywayConfig` | `db.rs::migrate()`（migrations/ を常に適用、dev のときは testdata/ も適用） |
| `config/MyBatisConfig` | `db.rs::create_pool()`（statement_timeout 30s） |
| `config/SecurityConfig` | `app.rs`（ミドルウェアの順序）＋ `security/*` |
| `config/WebConfig` | `app.rs`（ログ出力ミドルウェア、login ルートだけにレート制限レイヤー） |
| `controller/*Controller` | `controller/*.rs`（ハンドラー関数） |
| `service/*Service` + `impl/*ServiceImpl` | `service/*_service.rs`（`trait XxxService` + `XxxServiceImpl`） |
| `repository/*Repository` + `mapper/*.xml` | `repository/*_repository.rs`（`trait XxxRepository` + `PgXxxRepository`） |
| `model/entity`, `model/dto`, `model/enums` | `model/entity`, `model/dto`, `model/enums`（serde の `rename_all = "camelCase"`） |
| `security/CustomUserDetails(Service)` | `security/auth.rs`（`load_user_by_username` と、ロック/無効の判定） |
| `security/PepperPasswordEncoder` | `security/password.rs` |
| `exception/*` | `exception/*`（`AppError: IntoResponse`） |
| `util/RateLimitInterceptor` | `util/rate_limit.rs` |
| `util/RequestLoggingInterceptor` | `util/request_logging.rs` |
| `util/PasswordHasher` + Gradle `hashPassword` | `src/bin/hash_password.rs`（`cargo run --bin hash_password -- <password> [pepper]`） |

---

## 4. アーキテクチャ設計

### 4.1 アプリ状態と依存性注入

```rust
pub struct AppState {
    pub user_service: Arc<dyn UserService>,
    pub batch_service: Arc<dyn OnlineBatchService>,
    pub auth: Arc<AuthManager>,          // ユーザー読み込み + パスワード照合
    pub sessions: Arc<SessionStore>,
    pub rate_limiter: Arc<LoginRateLimiter>,
    pub config: Arc<AppConfig>,
}
```

- trait オブジェクトで差し替え可能にし、ハンドラーのテストでは偽物の Service、Service のテストでは偽物の Repository を注入する。mockall ではなく、メモリ上で動く手書きの偽物を使う（状態を持つので「10 回失敗でロック」のような流れをそのまま確かめられ、任意の操作を失敗させる機能でエラー経路も網羅できるため）
- async trait はネイティブの `async fn in trait` を使い、`dyn` 互換が必要な箇所だけ `#[async_trait]` か `Pin<Box<dyn Future>>` を返す形にする

### 4.2 トランザクション

`UserServiceImpl` の `@Transactional` の範囲を再現する（create は exists → insert → 再取得、update は取得 → exists → update → 再取得）。

- `trait UserStore { async fn begin(&self) -> Result<Box<dyn UserRepository>>; }` でトランザクションを開始し、`UserRepository` は Mapper 相当のメソッドと `commit(self: Box<Self>)` を持つ（Phase 2 で実装済み）
- 本番実装（`PgUserStore`）は `sqlx::Transaction<'static, Postgres>` を包む。commit は所有権ごと消費するので確定後の利用はコンパイルエラーになり、commit せずに破棄するとロールバックされる。Service のテストではモックに差し替える
- `readOnly = true` のメソッド（findAll / findById）や認証時のユーザー読み込みも同じく `begin()` 経由にする（Java 版も読み取り専用トランザクションの中で実行している）
- `OnlineBatchJobRepository` は Java 版でもトランザクションを使わないため、プールに対して 1 文ずつ実行する（`&self` のメソッド）

### 4.3 リクエスト処理の順序（Spring Security のフィルターチェーンに合わせる）

```
1. ログ出力（開始・終了、処理時間）                  ← RequestLoggingInterceptor
2. セキュリティヘッダーの付与（全レスポンス）
3. セッションの読み込み（Cookie JSESSIONID → SessionStore、アイドル期限の判定・更新）
4. CSRF の遅延トークン: Cookie に XSRF-TOKEN が無ければ生成して Set-Cookie
5. CSRF 検証: GET/HEAD/OPTIONS/TRACE 以外。/api/v1/auth/login は除外
      → 失敗したら 403 FORBIDDEN（application/json;charset=UTF-8）
6. 認証: /api/v1/auth/login 以外で未認証なら 401 UNAUTHORIZED（application/json;charset=UTF-8）
7. URL レベルの認可: /api/v1/users/** は ADMIN・MANAGER のみ → 403（charset 付き）
8. レート制限（/api/v1/auth/login のみ。ボディの解析より前）   ← HandlerInterceptor の位置
9. ルーティング・ボディの解析・バリデーション・ハンドラー
      メソッドレベルの認可（@PreAuthorize 相当）→ 403（charset なしの application/json）
```

CSRF 検証が認証より先にあるため、「未認証かつ CSRF トークンなしの POST」は 401 ではなく 403 になる。これも再現する。

---

## 5. コンポーネント別の移植仕様

### 5.1 設定

| Java のプロパティ | Rust の設定キー / 環境変数 | 既定値 |
|---|---|---|
| `spring.datasource.url` | `DB_URL` | dev: `postgres://localhost:5433/appdb` |
| `spring.datasource.username/password` | `DB_USERNAME` / `DB_PASSWORD` | dev: `appuser` / `apppassword` |
| `spring.session.timeout` | `SESSION_TIMEOUT`（秒） | 1800 |
| `app.security.pepper` | `APP_PEPPER` | dev: `dev-pepper-change-in-production`、test: `test-pepper-value`、本番は**未設定なら起動失敗** |
| `server.servlet.session.cookie.secure` | `SESSION_COOKIE_SECURE` | 本番 true / dev false |
| `server.port` | `SERVER_PORT` | 8080 |
| `spring.flyway.locations` | プロファイルで決める | dev のときだけ testdata/ も適用 |
| ログレベル | `RUST_LOG`（プロファイルごとに既定値あり） | dev: DEBUG / それ以外: INFO |
| （JVM の既定ロケール） | `APP_DEFAULT_LOCALE`（`ja` / `en`） | システムロケール（§2-6） |

### 5.2 DB・マイグレーション

- `migrations/` の SQL は Flyway の V1〜V3 と**同一内容**にする（ファイル名だけ sqlx 形式にする）。テストデータ V100 は `testdata/` に置き、別の `Migrator` で `set_ignore_missing(true)` を付けて適用する（2 つの Migrator が同じ `_sqlx_migrations` テーブルを共有するため）
- **タイムゾーン**: PgJDBC はセッションの TimeZone に JVM の既定タイムゾーンを設定するので、`CURRENT_TIMESTAMP` はアプリのローカル時刻で `TIMESTAMP` 列に入る。sqlx は起動パラメーターで `TimeZone=UTC` を送る（接続文字列の `options` で指定しても上書きされる）ため、`after_connect` で `set_config('TimeZone', <名前>)` を実行する。名前は JVM と同様に環境変数 TZ を優先し、次に iana-time-zone で取得する
- 取得は `query_as!`（コンパイル時に検証）を使う。`.cargo/config.toml` で `SQLX_OFFLINE=true` を既定にし、コミットした `.sqlx/` で型検査する（ビルドに DB は不要）。SQL を変更したら `backend/scripts/sqlx-prepare.sh` で `.sqlx/` を作り直す。このスクリプトは一時的な PostgreSQL コンテナにマイグレーションを流し、`SQLX_OFFLINE_DIR` を指定してビルドする（Nix の sqlx-cli 0.8 とクレート 0.9 のバージョン差を避けるため `cargo sqlx prepare` は使わない）
- 列挙型の列は `AS "role: UserRole"` の型指定で読み、未知の値はデコードエラーにする（MyBatis の EnumTypeHandler と同じ）
- 接続失敗時の動作: 認証エラーなどは即座に失敗し、接続拒否（DB が起動途中など）だけ `acquire_timeout`（30 秒、HikariCP の connectionTimeout と同じ）まで再試行する
- `statement_timeout = 30s`（MyBatis の `defaultStatementTimeout`）を接続時に設定する

### 5.3 パスワード（PepperPasswordEncoder）

- 保存形式 `<Base64(32 バイトのアプリソルト)>:<argon2id PHC 文字列>`。ハッシュ対象は `pepper + appSalt + raw` の UTF-8 バイト列
- Argon2id のパラメーター: salt 16 / hash 32 / p=1 / m=65536 / t=3、バージョン 0x13。Spring は Base64 を標準アルファベット・パディングなしで出力するので、PHC 形式としてそのまま `argon2` クレートで解析できる
- `:` が無い、または PHC として解析できない → `false`（例外にしない）
- Argon2 は 64MiB・数十 ms の CPU 処理なので、`spawn_blocking` で実行する
- **互換テスト**: `V100__dev_testdata.sql` の 3 つのハッシュが `Password1!` と dev の pepper で照合に成功することをテストで確認する

### 5.4 認証（DaoAuthenticationProvider の再現）

`POST /api/v1/auth/login` の判定順序（Spring の動作に合わせる）:

1. レート制限（§5.9）
2. JSON の解析 → `LoginRequest` の検証（`@NotBlank` × 2）
3. `findByUsername`。見つからない場合は、**タイミング攻撃対策として固定のダミーハッシュで照合を 1 回実行**してから `INVALID_CREDENTIALS`（失敗回数の記録は行われない）
4. `locked_until > now` → `ACCOUNT_LOCKED`（パスワードの照合より先。401）
5. `enabled = false` → `ACCOUNT_DISABLED`（401）
6. パスワード不一致 → `recordLoginFailure`（失敗回数 +1。加算前の値 +1 が 10 以上なら 30 分ロック）→ `INVALID_CREDENTIALS`
7. 成功 → 既存のセッションを破棄 → 新しいセッションを作り、**ログイン時点の User のスナップショット**を保存 → `resetFailedLoginAttempts` → `200 {"data": UserResponse}`

- `GET /api/v1/auth/me` はセッション内のスナップショットを返す（DB から再取得しない。ロール変更や削除はログインし直すまで反映されない。現行どおり）
- `POST /api/v1/auth/logout` はセッションを破棄して `204`。JSESSIONID を消す Set-Cookie は出さない（現行どおり）。CSRF トークンも作り直さない

### 5.5 セッション（自前実装）

- `DashMap<SessionId, SessionEntry { user: User, last_access: Instant }>`。アイドル時間が `SESSION_TIMEOUT` を超えたら無効
- 期限切れのエントリはバックグラウンドタスクで定期的に削除する
- Cookie は `JSESSIONID=<id>; Path=/; HttpOnly; SameSite=Lax`、`Secure` は設定に従う。`Max-Age` / `Expires` は付けない
- `maximumSessions(1)` は、独自のログインコントローラーでは SessionRegistry に登録されないため**現行では実質無効**。移植しない（差分テストで同時ログインが両方有効なことを確認する）
- 未認証の **GET**（HEAD は含まない）で保護リソースにアクセスすると、Spring は RequestCache のためにセッション（ユーザーなし）を作って JSESSIONID を発行する。ただし favicon、`X-Requested-With: XMLHttpRequest`、Accept のいずれかの型が `application/json`・`multipart/form-data`・`text/event-stream` と互換（`application/*`, `text/*`, `application/*+json` を含む。`*/*` はパラメーター付きでも無視）の場合は作らない。解析できない Accept は「互換なし」扱い。フロントエンドの fetch は Accept `*/*` なので作られる側（§6.4 で確認済み）。これも再現する

### 5.6 CSRF（CookieCsrfTokenRepository + CsrfTokenRequestAttributeHandler）

- Cookie `XSRF-TOKEN`（HttpOnly なし、Path=/、`Secure` はリクエストが HTTPS のときだけ、SameSite なし、セッション Cookie）
- 値は UUID v4。リクエストに Cookie が無いときだけ生成して Set-Cookie する（CsrfCookieFilter の遅延評価を解決する動作）
- 検証: ヘッダー `X-XSRF-TOKEN`（またはパラメーター `_csrf`）と Cookie の値を定数時間で比較する。XOR マスクはしない（`CsrfTokenRequestAttributeHandler`）

### 5.7 セキュリティヘッダー（Spring Security の既定値＋設定内容）

| ヘッダー | 値 |
|---|---|
| X-Content-Type-Options | `nosniff` |
| X-Frame-Options | `DENY` |
| X-XSS-Protection | `0` |
| Cache-Control | `no-cache, no-store, max-age=0, must-revalidate` |
| Pragma | `no-cache` |
| Expires | `0` |
| Referrer-Policy | `strict-origin-when-cross-origin` |
| Strict-Transport-Security | `max-age=31536000 ; includeSubDomains`（**HTTPS のリクエストに対してだけ付ける**。Spring の既定の動作） |

CSP と Permissions-Policy は仕様書にはあるが**現行コードでは設定されていない**ので付けない（完全互換）。

### 5.8 認可

- URL レベル: `/api/v1/users` と `/api/v1/users/*` は ADMIN・MANAGER のみ
- メソッドレベル: POST / PUT / DELETE `/api/v1/users/**` は ADMIN のみ。ハンドラー先頭のエクストラクター（`RequireRole<Admin>` など）で判定し、403 はグローバル例外ハンドラーと同じ形（charset なし）で返す

### 5.9 レート制限

- `/api/v1/auth/login` のみ。IP ごとに 60 リクエスト/分。バースト 60、1 秒に 1 個ずつ補充（Bucket4j の greedy refill 相当 → governor の `Quota::per_minute(60)`）
- IP は `X-Forwarded-For` の先頭要素（trim）、無ければ接続元アドレス（`ConnectInfo<SocketAddr>`）。ヘッダーを無条件に信用する点も現行どおり
- 超過したら `429 RATE_LIMIT_EXCEEDED`（application/json;charset=UTF-8）
- バケットの Map は無制限に増える（現行どおり。§6.3 に記載）

### 5.10 オンラインバッチ

- `start`: 検証 → INSERT（状態 ACCEPTED、イベント「ジョブを受け付けました」）→ `TaskTracker::spawn` で `process` を起動 → `findById` の結果を `201` で返す
- `process`: Java の実装と同じ手順（件ごとに再取得 → 開始イベント → sleep → 再取得 → 失敗判定 / 完了イベント）
- **sleep と中断**: `tokio::select! { _ = sleep(delay) => …, _ = cancel.cancelled() => mark_interrupted }`。シャットダウン（SIGTERM / Ctrl-C）でキャンセルし、`TaskTracker::wait` で「ジョブが中断されました」の更新が終わるまで待ってから終了する（`@PreDestroy shutdownNow` 相当）
- `process` 中の DB エラーは握りつぶしてログに出すだけにする（現行は `executor.submit` の Future を誰も見ていないため、エラーは表に出ない）
- 起動時に RUNNING のまま残ったジョブを回復する処理は**しない**（現行どおり）
- `progressPercent = processed * 100 / total`（整数除算）、`recentEvents` は最大 8 件で新しい順、JSON 文字列として TEXT 列に保存する

### 5.11 ユーザー管理

- ページング: `page`（既定 1）、`size`（既定 20）は **i32**。`offset = (page - 1) * size` は Java の int と同じ**ラップアラウンド**（`wrapping_*`）で計算する
- `totalPages = ceil(total as f64 / size as f64) as i32`。Rust の `f64 as i32` は飽和し NaN を 0 にするので、Java の `(int)` キャストと同じ結果になる（size=0 → `i32::MAX`、total=0 かつ size=0 → 0）
- create / update / delete のロジックは現行と同じ（重複チェック → 409、見つからない → 404）

---

## 6. 互換性仕様（再現すべき細部）

### 6.1 JSON の形式

- フィールド名は camelCase、フィールドの順序は Java の record の定義順と同じ、`null` のフィールドも出力する
- `ErrorResponse`: `{code, message, details, timestamp}`。`details` は空でも `[]` を出す
- Content-Type: ハンドラーからの応答は `application/json`。セキュリティ層（401 / URL レベルの 403 / CSRF の 403）と 429 は `application/json;charset=UTF-8`

### 6.2 日時の書式（3 種類あるので注意）

| 用途 | Java の書式 | 例 |
|---|---|---|
| DTO の `LocalDateTime` 項目（createdAt など） | Jackson の `ISO_LOCAL_DATE_TIME`: 秒は常に出力、小数部は**末尾の 0 を削除した最短桁** | `2026-04-25T10:00:01.12` / `2026-04-25T10:00:00` |
| `recentEvents` の先頭（`LocalDateTime.toString()`） | 秒と小数部が 0 なら**秒を省略**、小数部は **3/6/9 桁単位** | `2026-04-25T10:00:03.120` / `2026-04-25T10:00` |
| `ErrorResponse.timestamp`（`Instant.toString()`） | UTC、秒は常に出力、小数部は 3/6/9 桁単位、末尾 `Z` | `2026-09-26T06:00:00.123456Z` |

- `now()` は**ナノ秒精度のまま**使う。JDK 25 on Linux の `Instant.now()` / `LocalDateTime.now()` はナノ秒（9 桁）で、recentEvents や ErrorResponse.timestamp にはそのまま出る（§6.4 で確認。当初の「マイクロ秒に切り捨て」は誤りだった）。DB に保存する日時は PgJDBC と同じく**マイクロ秒に四捨五入**する（sqlx は切り捨てるため自前で丸める）
- `util/json_time.rs` に 3 種類のフォーマッターを実装し、それぞれ単体テストで境界値（小数部 0、ちょうど 0 秒、100ms など）を確認する

### 6.2.1 リクエストの解析（Jackson の動作）

- 解析できない JSON、型の違い、enum の不正な値、i32 のオーバーフロー → `400 VALIDATION_ERROR`「リクエストボディの形式が正しくありません」
- Jackson の型変換は寛容で、§6.4.3 の規則（実機で確認済み）をすべて再現する。serde の derive では再現できない（重複キーをエラーにする、数値の元の表記が失われる等）ため、本文を「キー → 生の JSON 値」の対応に読み込み（重複キーは後勝ち）、項目ごとに Jackson 互換の変換関数で取り出す
- 未知のフィールドは無視する（Spring Boot の既定）
- Content-Type が JSON 以外 → 現行ではグローバルハンドラーで 500 になる見込み（`HttpMediaTypeNotSupportedException` を `Exception` のハンドラーが拾うため）。Phase 1 ではこの見込みどおり 500 で実装した。差分テストで確認する

### 6.2.2〜6.2.5 バリデーション規則（Hibernate Validator の意味を再現）

| 制約 | 再現のポイント |
|---|---|
| `@NotBlank` | Hibernate 9.0.1 は `String.isBlank()`（`Character.isWhitespace` 基準）で判定する。**全角スペース（U+3000）だけの文字列も空白扱い**。U+00A0 / U+2007 / U+202F は空白扱いしない。Rust の `char::is_whitespace` とは範囲が違うため自前で判定する（jar の逆アセンブルで確認。当初の「trim 相当」は誤りだった） |
| `@Size` | 長さは **UTF-16 のコード単位数**（`encode_utf16().count()`）で数える |
| `@Email` | Hibernate の `AbstractEmailValidator` / `DomainNameUtil` を移植する（null と空文字は有効）。最後の `@` で分割し、ローカル部は 64（UTF-16 単位）以内かつ正規表現に一致すること。ドメイン部は「末尾が `.` でない」「`java.net.IDN.toASCII` が成功する（nameprep → punycode、各ラベル 63 文字以内、空ラベル不可、区切り文字は `.` `。` `．` `｡`）」「ASCII 化後 255 文字以内」「正規表現（変換前の文字列に適用）に一致」のすべてを満たすこと。nameprep は stringprep クレート（RFC 3491）を使う |
| `@Pattern`（パスワード） | 先読みを使うため Rust の regex では書けない → 同じ意味の判定を手書きする: 英小文字・英大文字・`[0-9]`・`[^a-zA-Z0-9]` をそれぞれ 1 文字以上含み、かつ Java の `.` に一致しない行終端文字（`\n` `\r` `\u0085` ` ` ` `）を含まない |
| `@Min` / `@Max` / `@NotNull` | null のときは `@NotNull` 以外は評価しない |

- `failureAtItem > totalItems` は Service 層の検査で、`400 VALIDATION_ERROR`（固有のメッセージ、`details: []`）を返す。Bean Validation より後に評価される
- 1 つのフィールドに複数の違反があるとき、Java では集合の順序が不定なので、どの 1 件が出るかも不定。Rust では `NotNull/NotBlank → Size → Email/Pattern → Min/Max` の順に固定し、フィールドの順序は DTO の定義順にする

### 6.2.6 バリデーションメッセージ（Hibernate Validator 9.0.1 から転記）

| 制約 | ja | en |
|---|---|---|
| NotBlank | 空白は許可されていません | must not be blank |
| NotNull | null は許可されていません | must not be null |
| Size | {min} から {max} の間のサイズにしてください | size must be between {min} and {max} |
| Email | 電子メールアドレスとして正しい形式にしてください | must be a well-formed email address |
| Min | {value} 以上の値にしてください | must be greater than or equal to {value} |
| Max | {value} 以下の値にしてください | must be less than or equal to {value} |
| Pattern | 正規表現 "{regexp}" にマッチさせてください | must match "{regexp}" |

- DTO で `message` を明示している制約（「ジョブ名は必須です」、パスワードの複雑性など）は、言語に関係なく固定の文言にする
- `Size` の `{max}` などの差し込みは、Java のアノテーションの値をそのまま使う（`@Size(max=255)` の min は 0、`@Size(max=40)` はメッセージ指定あり）

### 6.3 既知の癖（完全互換のため意図的に再現するもの）

移植時に気づいた、現行の不具合や仕様との差。**すべて再現する**。直す場合は別タスクとしてユーザーの判断を仰ぐ。

| # | 現行の動作 | 備考 |
|---|---|---|
| 1 | レート制限は 60 回/分（仕様書は 10 回/分） | |
| 2 | ロック中のログインは **401** `ACCOUNT_LOCKED`（フロントエンドは 423 を想定した分岐を持つ） | |
| 3 | ロック / 無効の判定がパスワードの照合より先 → パスワードを知らなくても状態が分かる | |
| 4 | ロック期限が切れた後、失敗回数はリセットされていない → 次の 1 回の失敗で再びロックされる | |
| 5 | `/me` はログイン時点のスナップショットを返す（削除・無効化・ロール変更されてもセッションは有効なまま） | |
| 6 | 未知のパス（認証済み）、`/users/abc` の型不一致、`page=0`（OFFSET が負）、負の size → **500**（グローバルハンドラー） | 差分テストで確認する |
| 7 | `size=0` → `totalPages = 2147483647` | |
| 8 | `UpdateUserRequest.email = ""` は検証を通り、空文字で更新される | |
| 9 | ユーザー名 / メールの重複チェックと INSERT の間の競合 → 一意制約違反で 500 | |
| 10 | ~~X-Forwarded-For を無条件に信用する~~ → **両版で修正済み**: 信頼プロキシ段数 `trusted_proxy_count`（既定 0 = XFF を信用しない）を設定し、XFF の右から N 番目を使う。レート制限の Map は増え続ける（未修正） | 修正済み |
| 11 | 再起動時、RUNNING のジョブは RUNNING のまま残る | |
| 12 | ~~CSP は付けない~~ → **両版で CSP `default-src 'none'; frame-ancestors 'none'` を追加**（API は JSON しか返さないため）。Permissions-Policy は付けない、HSTS は HTTPS のときだけ | 一部修正 |
| 13 | ログイン時に CSRF トークンを作り直さない | |
| 14 | 405 のときは `METHOD_NOT_ALLOWED`（ErrorCode enum には無いコード） | |
| 15 | Jackson の寛容な型変換（数値→文字列など。§6.4.3）。ただし**序数→enum は両版で拒否するよう修正済み**（Java は `EnumFeature.FAIL_ON_NUMBERS_FOR_ENUMS`） | 確認済み / 一部修正 |
| 16 | 未認証の GET で、ユーザーなしのセッションが作られ JSESSIONID が発行される | 確認済み |

**再現しない差異（ユーザー確認済み）**

| # | Java 版 | Rust 版 | 理由 |
|---|---|---|---|
| D1 | JSON 本文のサイズ上限なし（Tomcat） | axum の既定の 2 MB を超えると 400 | DoS 耐性のため（2026-09-26 ユーザー確認） |
| D2 | バリデーションの details の並び順・1 項目に複数違反があるときの選択が不定 | 固定順（§6.4.4） | 計画時に決定 |
| D3 | OPTIONS の Allow ヘッダーの並び順が起動ごとに変わる（Phase 5 の観察時と Phase 6 の差分テストで異なった） | Phase 5 で観察した並びに固定 | Java 版の並びが不定で再現できないため（メソッドの集合は一致） |

### 6.4 Java 版の観察結果（2026-09-26、Phase 3 着手時に実機で確認）

Java 版を dev プロファイルで起動し、curl で応答を観察した結果。推測で実装しないよう、ここに記録した事実を正とする。

#### 6.4.1 Cookie とセッション

| 場面 | 応答 |
|---|---|
| XSRF-TOKEN Cookie を持たないリクエスト（成功・エラーを問わず全応答） | `Set-Cookie: XSRF-TOKEN=<UUID>; Path=/`（HttpOnly・Secure・SameSite なし） |
| 未認証 GET、Accept `*/*` | 401 ＋ `Set-Cookie: JSESSIONID=<32桁の16進大文字>; Path=/; HttpOnly; SameSite=Lax`（ユーザーなしのセッション） |
| 未認証 GET、Accept `application/json` | 401、JSESSIONID は発行しない |
| ログイン成功 | 200 ＋ 新しい JSESSIONID（既存のセッションがあっても作り直す）。XSRF-TOKEN は作り直さない |
| ログアウト | 204、Set-Cookie なし、Content-Type なし |
| 認証済みの通常のリクエスト | Set-Cookie なし |

#### 6.4.2 ステータスと Content-Type

| 場面 | ステータス | Content-Type |
|---|---|---|
| 未認証（ログイン以外） | 401 UNAUTHORIZED | `application/json;charset=UTF-8` |
| CSRF トークンなし・不一致（未認証でも） | 403 FORBIDDEN | `application/json;charset=UTF-8` |
| USER ロールで /api/v1/users | 403 FORBIDDEN | `application/json;charset=UTF-8` |
| MANAGER で POST /api/v1/users（メソッドレベル） | 403 FORBIDDEN | `application/json` |
| 認証済みで未知のパス、`/users/abc`、`page=0` | 500 | `application/json` |
| Content-Type `text/plain` の本文 | 500 | `application/json` |
| 本文なし、JSON 以外、トップレベルが配列・文字列・null、末尾に余分な文字 | 400「リクエストボディの形式が正しくありません」 | `application/json` |
| 未対応メソッド（`PUT /auth/me`、`GET /auth/login` など） | 405 METHOD_NOT_ALLOWED | `application/json` |
| レート制限超過 | 429 | `application/json;charset=UTF-8` |
| `size=0` | 200、`totalPages: 2147483647` | `application/json` |

- セキュリティヘッダーは全応答に `X-Content-Type-Options: nosniff`, `X-XSS-Protection: 0`, `Cache-Control: no-cache, no-store, max-age=0, must-revalidate`, `Pragma: no-cache`, `Expires: 0`, `X-Frame-Options: DENY`, `Referrer-Policy: strict-origin-when-cross-origin`。HSTS・Vary は出ない
- CSRF トークンはヘッダー `X-XSRF-TOKEN` のほか、クエリパラメーター `_csrf` でも受け付ける
- レート制限は `POST /api/v1/auth/login` のみ。60 回までは通り 61 回目から 429、1 秒ごとに 1 回分回復、IP（X-Forwarded-For の先頭）ごとに独立。`GET /api/v1/auth/login` はハンドラーが無く 405 が先に返るため対象外

#### 6.4.3 リクエスト本文の型変換（Jackson）

| 項目の型 | 受け付ける値 | エラー（400「形式が正しくありません」） |
|---|---|---|
| Integer | 整数（int の範囲内）、小数（int の範囲内なら 0 方向に切り捨て: `2.5`→2, `-2.9`→-2, `2e0`→2）、文字列（前後の空白を除いて `Integer.parseInt`: `" 2"`, `"+3"`, Unicode の数字 `"٣"`→3）、空文字・空白だけの文字列→null、null | 範囲外（`2147483648`, `1e10`, `2147483647.9`）、`"2.5"`, `"3.0"`, `"0x10"`, `"abc"`, 真偽値、配列、オブジェクト |
| String | 文字列、数値（**元の表記のまま**: `1e2`→`"1e2"`, `1.50`→`"1.50"`, `-0`→`"-0"`）、真偽値（`"true"`/`"false"`）、null | 配列、オブジェクト |
| Boolean | 真偽値、整数（0→false、それ以外→true）、文字列（前後の空白を除いて `true`/`false`/`True`/`False`/`TRUE`/`FALSE`）、空文字・空白だけ→null（Phase 3 では「空白だけ→false」と誤読していた。直前の値が false だったため。Phase 6 の差分テストで訂正）、null | 小数、`"yes"`, `"tRuE"` |
| enum（role） | 名前（前後の空白は無視: `" USER"`）、null | **序数（`0`, `"2"`, `" 1 "` など。セキュリティ上の理由で両版とも拒否するよう変更）**、小数、空文字・空白だけ、小文字の名前、真偽値、配列、オブジェクト |

- 同じキーが重複したら後の値を使う。未知のキーは無視する
- 省略した項目と明示的な `null` は同じ扱い（`processingDelayMs` はどちらも既定値 400）

#### 6.4.4 バリデーションの details

- 項目の並び順と、1 項目に複数の違反があるときにどの違反を返すかは、リクエストや言語によって変わった（例: ユーザー名 `" "` は NotBlank と Size の両方に違反し、Java は Size のメッセージを返した）。計画どおり Rust 版は固定順（DTO の項目順、`NotNull/NotBlank → Size → Email/Pattern → Min/Max`）にする。**この点は Java 版と一致しない既知の差異**とする

#### 6.4.6 クエリ・パスパラメーターと HTTP メソッド（Phase 5 着手時に確認）

- `page` / `size`（int）と `{id}`（long）は Spring の `NumberUtils.parseNumber` で変換される: 空白は**どこにあっても**取り除く（`" 1 2"` → 12）、`0x` / `#` で始まれば 16 進（`-0x1` → -1）、それ以外は 10 進（`010` → 10、`+1` → 1、Unicode の数字・全角数字も可）。小数・範囲外・解析できない値は 500
- クエリの値が空（`page=`）なら既定値。同じ名前が複数あれば最初の値
- 405 には `Allow` ヘッダーを付けない（Content-Type は `application/json`）
- 認証済みの OPTIONS は 200・本文なし・`Allow` 付き（`/users`: `POST,GET,HEAD,OPTIONS`、`/users/{id}`: `GET,HEAD,DELETE,PUT,OPTIONS`、`/online-batch-jobs`: `GET,HEAD,POST,OPTIONS`、`/online-batch-jobs/{id}` と `/auth/me`: `GET,HEAD,OPTIONS`、`/auth/login` と `/auth/logout`: `POST,OPTIONS`）。`/auth/login` は未認証でも 200。未知のパスへの OPTIONS は 500
- 末尾に `/` を付けたパス（`/auth/me/`）は未知のパス扱いで 500

#### 6.4.5 認証

- 存在しないユーザー名でも、ダミーのハッシュ照合（約 0.6 秒）をしてから `INVALID_CREDENTIALS` を返す
- 無効化されたユーザーは、パスワードが正しくても誤っていても `ACCOUNT_DISABLED`（失敗回数は増えない）
- メソッドレベルの権限チェック（`@PreAuthorize`）は、本文の解析・バリデーション・パスパラメーターの変換の**後**に行われる。MANAGER が不正な本文で `POST /users` → 400、`DELETE /users/abc` → 500、`DELETE /users/999` → 403。Rust 版はハンドラーの本体の先頭で権限を確認する
- 10 回失敗で 30 分ロック。ロック中はパスワードに関係なく `ACCOUNT_LOCKED`、ロックと無効化が重なればロックが優先。ロックの期限が切れた後は 1 回の失敗で再ロック（失敗回数はリセットされていないため）

---

## 7. テスト戦略

### 7.1 テストの対応

| Java のテスト | Rust のテスト | 方式 |
|---|---|---|
| `controller/*ControllerTest`（@WebMvcTest） | `tests/api_*.rs` または各 controller の `#[cfg(test)]` | `build_app(state)` にモックの Service を注入し、`tower::ServiceExt::oneshot` でリクエストを送る。セッションや CSRF も通した状態で確認する |
| `service/*ServiceTest`（Mockito） | `service/*` の `#[cfg(test)]` | 偽物の Repository を使う。バッチは tokio の時間を止めて進める（`start_paused`） |
| `repository/*RepositoryTest`（Testcontainers） | `tests/repository_*.rs` | testcontainers-rs で `postgres:18.7` を起動し、マイグレーションを適用する |
| `config/SecurityConfig(Integration)Test` | `tests/security_*.rs` | ヘッダー、CSRF、401/403 の形、ミドルウェアの順序 |
| `exception/GlobalExceptionHandlerTest` | `exception/*` の `#[cfg(test)]` | |
| `security/*Test` | `security/*` の `#[cfg(test)]` | dev データのハッシュとの照合を含む |
| `util/*Test` | `util/*` の `#[cfg(test)]` | 日時の書式、バリデーション、レート制限 |
| `ArchitectureTest`（ArchUnit） | `tests/architecture.rs` | §7.3 |

### 7.2 カバレッジ

- `cargo llvm-cov --fail-under-lines 100 --fail-under-regions 100`（stable）
- 除外は `--ignore-filename-regex` で `src/main.rs`、`src/bin/`、`src/test_support/` のみにする（Java が `Application` と `PasswordHasher` を除外し、テストコードを計測しないのに相当。`src/test_support/` は単体テスト用の偽物の Repository などを置く `#[cfg(test)]` のモジュール）。`#[coverage(off)]` は nightly 専用なので使わない
- テストコード内の `assert!(matches!(..))` は「一致しなかった側」が未到達のリージョンとして数えられるため、`assert_eq!` やエラーメッセージの比較で書く
- **リスク**: `?` 演算子のエラー側もリージョンとして数えられるため、リージョン 100% は Java の C1 100% より手間がかかる。Repository の trait をモックできるようにして、エラー経路を注入できるようにする。どうしても到達できないリージョンが残った場合は、除外方法をユーザーに相談する

### 7.3 アーキテクチャテスト（ArchUnit の置き換え）

`tests/architecture.rs`。`syn` で `src/**/*.rs` を解析し（`#[cfg(test)]` の要素と `src/test_support/`、クレートのルート `lib.rs` は除く）、`crate::<モジュール>` への参照から最上位モジュール間の依存グラフを作って検査する（Phase 5 で実装）。

モジュールと Java 版のレイヤーの対応: `controller` → Controller、`service` → Service、`repository` → Repository、`model` → Model、`security` → Security、`exception` → Exception、`util` / `web` → Util、`config` / `db` / `logging` / `state` → Config。

- Rule 1: レイヤー間のアクセス行列（Controller は誰からも参照されない（ルートの組み立てのみ）、Service ← Controller/Security/Config、Repository ← Service/Security/Config、Model ← Controller/Service/Repository/Security/Exception/Util/Config）
- Rule 2: `controller` は `repository` に依存しない
- Rule 3: `controller` は `model::entity` に依存しない
- Rule 7: 最上位モジュール間に循環依存がない

Rule 7 を満たすため、Phase 5 でモジュールを整理した: `util` は他のモジュールに依存しない部品（日時・数値・JSON の読み取り・バリデーション）だけにし、ミドルウェアと抽出器（リクエスト本文、セキュリティのフィルター、レート制限・ログのミドルウェア）は新設の `web` に、レートリミッター本体は `security` に移した。検査が違反を検出できることは、違反する参照を一時的に入れて確認済み。

### 7.4 E2E と差分テスト → §8.3

---

## 8. 実装フェーズ

各フェーズの完了条件は「fmt / clippy / テスト / カバレッジがすべて通ること」。

### Phase 0: リポジトリの準備
- `frontend/`、`compose.yaml`（ポート 5433 に変更）、`renovate.json`、frontend / renovate の CI をコピーする
- `flake.nix`（rust-overlay、cargo-llvm-cov、sqlx-cli、cargo-deny、cargo-audit、nodejs-slim_26、pnpm_12、postgresql_18）
- `backend/` の雛形（Cargo.toml、rust-toolchain.toml、lint 設定、空の `build_app`）
- `backend.yaml` の CI 骨格（fmt → clippy → test → llvm-cov → deny/audit）

### Phase 1: 基盤
- 設定の読み込み、ログ、DB プール（TimeZone / statement_timeout）、マイグレーション（dev のときは testdata も）
- `ErrorCode` / `AppError` / `ErrorResponse`、日時フォーマッター 3 種、JSON 抽出エラーの 400 変換
- バリデーション（Hibernate 互換の判定、ロケール付きメッセージ、details の組み立て）

### Phase 2: Repository 層
- `UserRepository`（13 メソッド）、`OnlineBatchJobRepository`（4 メソッド）を trait と Pg 実装で作る
- testcontainers で結合テスト（`UserRepositoryTest` / `OnlineBatchJobRepositoryTest` の観点を移す）

### Phase 3: セキュリティ
- PepperPasswordEncoder（dev データとの互換テスト）、`hash_password` バイナリ
- セッションストア、CSRF、認証（§5.4 の順序）、認可のエクストラクター、セキュリティヘッダー、レート制限、ログ出力
- ミドルウェアの順序のテスト（§4.3 の各段で止まるケースを網羅）

### Phase 4: Service 層
- `UserServiceImpl`（UnitOfWork 経由のトランザクション）、`OnlineBatchServiceImpl`（TaskTracker / CancellationToken）
- mockall による単体テスト（`UserServiceTest` 293 行、`OnlineBatchServiceTest` 256 行の観点を移す）

### Phase 5: Controller・ルーティング
- auth / users / online-batch-jobs の 11 エンドポイント、405 / 未知のパスの扱い、グレースフルシャットダウン
- ハンドラーのテスト

### Phase 6: 互換性の検証
1. **差分テスト**: Java 版（8080、DB 5432）と Rust 版（8081、DB 5433）を同時に起動し、同じシナリオ（正常系、§6.2.1 の入力、§6.3 の各項目、認証・CSRF・レート制限の境界）を両方に送って、ステータス・ヘッダー（Content-Type、Set-Cookie の属性、セキュリティヘッダー）・ボディを比較する。id / 日時 / トークンは正規化してから比較する。`backend/tests/compat/` に reqwest で実装し、`COMPAT_JAVA_URL` が設定されているときだけ実行する
2. 差分が出たら §2-10 に従う（再現するか許容するかをユーザーに確認）
3. **E2E**: `frontend/e2e` の Playwright テストを**無改修で** Rust 版に対して実行し、すべて通ること
4. 手動確認: webapp-spec.md §9.5 のオンラインバッチデモの手順

#### Phase 6 の結果（2026-09-26）

- 差分テスト `backend/tests/compat.rs`: 150 ステップ（未認証・ADMIN・MANAGER・USER、型変換、バリデーション、405/OPTIONS/未知のパス、バッチ、無効化・ロック、レート制限）で **差異 0 件**。初回の差異 3 件は、Phase 3 の観察の誤読（Boolean の空白だけの文字列は null）の修正と、既知の差異 D3（Allow の並び順）で解消した
- 実行方法: Java 版（8080）と Rust 版（`APP_PROFILE=dev SERVER_PORT=8081 DB_URL=...`）をそれぞれ**新しい DB** で起動し、`COMPAT_JAVA_URL=http://localhost:8080 COMPAT_RUST_URL=http://localhost:8081 cargo test --test compat -- --nocapture`
- フロントエンド（無改修）: lint 成功、Vitest 165 件成功、Playwright E2E は **chromium / firefox / webkit の 51 件すべて成功**（当初は firefox / webkit を未実行と記録していたが、原因はシステムライブラリの不足ではなく、Nix の開発シェルでの依存確認の誤検知だった。webapp-spec.md §10 の注記を参照）
- SIGTERM でバッチが「ジョブが中断されました」になってから終了することを実サーバーで確認（Phase 5）

### Phase 7: ドキュメント・仕上げ
- `backend/README.md`（起動、curl の例、hash_password、DB を作り直す手順）
- `AGENTS.md`、`webapp-spec.md` の改訂（§9）
- CI にカバレッジの閾値を入れ、ブランチ保護で必須にする

## 9. webapp-spec.md の改訂箇所

§2.2 技術スタック、§3.2〜3.3 レイヤー / モジュール構成、§5.4〜5.6 バリデーション・例外・ログ、§6.1 と §6.3 のマイグレーション・DB アクセス、§7 の実装記述（Spring Security の用語 → 自前ミドルウェア）、§9 開発環境（JDK/Gradle → Rust/cargo、ポート 5433、環境変数）、§10 テスト戦略（JaCoCo → cargo-llvm-cov、コード例）、Appendix B（build.gradle → Cargo.toml）。API 仕様（§5.1〜5.3, 5.7, 7.6, Appendix A）は変更しない。

## 10. 受け入れ基準

- [x] `frontend/` を無改修のまま、Vitest と Playwright が Rust 版に対して通る（chromium / firefox / webkit で確認）
- [x] 差分テストで、承認済みの差異以外に違いがない
- [x] dev プロファイルで `admin` / `manager` / `user1`（パスワード `Password1!`）でログインできる（既存のハッシュをそのまま使う）
- [ ] CI（fmt / clippy -D warnings / test / 行・リージョン 100% / cargo deny / cargo audit）がすべて通る
- [x] SIGTERM で実行中のジョブが FAILED「ジョブが中断されました」になってからプロセスが終了する

## 11. 対象外

- フロントエンドのコード変更
- devcontainer、本番用コンテナイメージ
- `.claude/` 配下のエージェント定義の移植（Java の記述に依存しているため。必要なら別途）
- §6.3 の癖の修正（別タスク）
- Java 版の DB との共用・データ移行
