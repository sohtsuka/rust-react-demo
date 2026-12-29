# 本番構成の API イメージ。
# ビルド → 実行を分け、実行イメージにはバイナリだけを置く。
# 設定 (config/*.toml) とマイグレーション (migrations/, testdata/) はコンパイル時に
# バイナリへ埋め込まれるため、実行イメージには配置しない。

FROM docker.io/library/rust:1.100.0-slim@sha256:24516ae4487ab804e3db145c93f7240e58e225587ab9b7c62ea31a218727bf67 AS build
WORKDIR /build
# DB に接続せずにビルドするため .sqlx/ のクエリ情報を使う
ENV SQLX_OFFLINE=true

COPY . .
RUN cargo build --release --locked --bin app --bin healthcheck

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd
WORKDIR /app
COPY --from=build /build/target/release/healthcheck healthcheck
COPY --from=build /build/target/release/app app

EXPOSE 8080
# APP_PEPPER は未設定だと起動しない (本番で必須)。DB_URL などは compose 側で渡す。
ENTRYPOINT ["/app/app"]
