# Backend

Rust (axum + sqlx) + PostgreSQL による RESTful API サーバー。`spring-react-demo/backend` (Java / Spring Boot) を
API・DB スキーマ・パスワードハッシュ形式まで互換のまま移植したもの (経緯は `../MIGRATION_PLAN.md`)。

## 前提

リポジトリのルートで `nix develop` を実行すると、必要なツールがそろったシェルに入る。

| ソフトウェア | バージョン |
|---|---|
| Rust | `rust-toolchain.toml` で固定 (1.98.1) |
| cargo-llvm-cov / cargo-deny / cargo-audit | Nix で導入 |
| PostgreSQL | 18.x (Podman / Docker のコンテナ) |
| Podman または Docker | DB の起動と結合テスト (testcontainers) に使う |

Podman を使う場合は、ソケットが必要 (`nix develop` がソケットを見つけると `DOCKER_HOST` を自動で設定する)。

```bash
mkdir -p /run/user/$(id -u)/podman
podman system service --time=0 unix:///run/user/$(id -u)/podman/podman.sock &
```

## 起動

```bash
# 1. DB (リポジトリのルートで。ホストのポートは 5433)
podman-compose up -d

# 2. バックエンド (dev プロファイル: マイグレーション + 開発用データを自動で適用)
cd backend
APP_PROFILE=dev cargo run --bin app
```

`http://localhost:8080` で待ち受ける。開発用ユーザーは `admin` / `manager` / `user1` (パスワードはすべて `Password1!`)。

### 設定

`config/application.toml` → `config/application-{profile}.toml` → 環境変数 の順に上書きされる (TOML はバイナリに埋め込み)。

| 環境変数 | 既定値 | 説明 |
|---|---|---|
| `APP_PROFILE` | (なし = 本番) | `dev` / `test` |
| `DB_URL` | `postgres://localhost:5433/appdb` | `postgres://` 形式 |
| `DB_USERNAME` / `DB_PASSWORD` | `appuser` / `apppassword` | |
| `APP_PEPPER` | dev: `dev-pepper-change-in-production` | **本番は必須** (未設定なら起動しない) |
| `SESSION_TIMEOUT` | `1800` | セッションのアイドルタイムアウト (秒) |
| `SESSION_COOKIE_SECURE` | 本番 `true` / dev `false` | JSESSIONID の Secure 属性 |
| `SERVER_PORT` | `8080` | |
| `APP_DEFAULT_LOCALE` | システムロケール | Accept-Language が無い・日英以外のときのバリデーションメッセージの言語 (`ja` / `en`) |
| `RUST_LOG` | dev: `info,app=debug,...` | ログのフィルター |

### DB を作り直す

マイグレーション SQL (適用済みのもの) を書き換えるとチェックサムが合わずに起動できない (Java 版の Flyway `repair()` 相当の処理はしない)。
開発環境では DB のボリュームを消して作り直す。

```bash
podman-compose down -v && podman-compose up -d
```

### パスワードのハッシュを作る

```bash
cargo run --bin hash_password -- 'Password1!' dev-pepper-change-in-production
```

## 動作確認 (curl)

```bash
curl -c cookies.txt -X POST http://localhost:8080/api/v1/auth/login \
  -H 'Content-Type: application/json' -d '{"username":"admin","password":"Password1!"}'
CSRF=$(grep XSRF-TOKEN cookies.txt | awk '{print $7}')
curl -b cookies.txt "http://localhost:8080/api/v1/users?page=1&size=20"
curl -b cookies.txt -X POST http://localhost:8080/api/v1/auth/logout -H "X-XSRF-TOKEN: $CSRF"
```

## テスト・品質チェック

CI (`.github/workflows/backend.yaml`) と同じもの:

```bash
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo cov            # テスト + カバレッジ (行・リージョン 100% 未満なら失敗。.cargo/config.toml のエイリアス)
cargo deny check     # ライセンス・脆弱性・取得元
cargo audit
```

| 種類 | 場所 | 方法 |
|---|---|---|
| 単体テスト | `src/**` の `#[cfg(test)]` | 偽物の Repository (`src/test_support/`) を使う |
| DB の結合テスト | `tests/db.rs`, `tests/repository_*.rs`, `tests/service_integration.rs`, `tests/api.rs` ほか | testcontainers で PostgreSQL 18.7 を起動 |
| アーキテクチャテスト | `tests/architecture.rs` | モジュール間の依存方向と循環を検査 (ArchUnit の置き換え) |
| 差分テスト | `tests/compat.rs` | Java 版と Rust 版に同じリクエストを送って応答を比べる (環境変数が無ければスキップ) |

### 差分テスト

Java 版 (8080) と Rust 版 (8081) を、それぞれ**新しい DB** (開発用データのみ) で起動してから実行する。

```bash
APP_PROFILE=dev SERVER_PORT=8081 DB_URL=postgres://localhost:5435/appdb cargo run --bin app &
COMPAT_JAVA_URL=http://localhost:8080 COMPAT_RUST_URL=http://localhost:8081 \
  cargo test --test compat -- --nocapture
```

### SQL を変更したとき

クエリはコンパイル時に検証しており、通常のビルドはコミット済みの `.sqlx/` を使う (DB 不要)。
SQL を追加・変更したら `.sqlx/` を作り直してコミットする。

```bash
./scripts/sqlx-prepare.sh
```

## 構成

```
src/
├── controller/   REST API のハンドラーとルーティング
├── service/      ビジネスロジック (trait + *Impl)
├── repository/   DB アクセス (trait + Pg*、SQL は query_as! でコンパイル時に検証)
├── model/        エンティティ・DTO・列挙型
├── security/     パスワード・セッション・CSRF・認証・レートリミッター
├── web/          ミドルウェアと抽出器 (セキュリティのフィルター・リクエスト本文・ログ)
├── exception/    エラーコードとエラーレスポンス
├── util/         他に依存しない部品 (日時・Jackson 互換の JSON 読み取り・バリデーション)
├── config.rs / db.rs / logging.rs / state.rs   設定・DB・ログ・依存の組み立て
└── bin/hash_password.rs
```

Java 版との互換のため、Java 版の癖 (未知のパスで 500 など) も意図的に再現している。一覧は `../MIGRATION_PLAN.md` §6.3、
Java 版の実機で確認した挙動は §6.4。
