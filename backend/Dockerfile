# 本番構成の API イメージ。
# ビルド → 実行を分け、実行イメージにはバイナリだけを置く。
# 設定 (config/*.toml) とマイグレーション (migrations/, testdata/) はコンパイル時に
# バイナリへ埋め込まれるため、実行イメージには配置しない。

FROM docker.io/library/rust:1.98.1-slim AS build
WORKDIR /build
# DB に接続せずにビルドするため .sqlx/ のクエリ情報を使う
ENV SQLX_OFFLINE=true

COPY . .
RUN cargo build --release --locked --bin app

FROM docker.io/library/debian:bookworm-slim
WORKDIR /app

# TLS は rustls を使うため OpenSSL は不要。証明書と、healthcheck 用の curl だけ入れる
# (このイメージの /bin/sh は dash で bash の /dev/tcp が使えないため)
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

# root では動かさない
RUN groupadd --system --gid 10001 app \
    && useradd --system --uid 10001 --gid app --no-create-home app
USER 10001:10001

COPY --from=build /build/target/release/app app

EXPOSE 8080
# APP_PEPPER は未設定だと起動しない (本番で必須)。DB_URL などは compose 側で渡す。
ENTRYPOINT ["/app/app"]
