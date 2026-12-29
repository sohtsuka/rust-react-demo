#!/usr/bin/env bash
# sqlx のクエリマクロ (query! / query_as! など) のオフライン用メタデータ (.sqlx/) を作り直す。
#
# 一時的な PostgreSQL コンテナにマイグレーションを適用し、その DB に接続してビルドすることで、
# マクロに .sqlx/ へメタデータを書き出させる。SQL を追加・変更したら実行してコミットすること。
# (sqlx-cli の `cargo sqlx prepare` 相当。sqlx-cli とクレートのバージョン差に左右されないよう自前で行う)
#
# 使い方: backend/ で ./scripts/sqlx-prepare.sh   (podman または docker が必要)
set -euo pipefail

cd "$(dirname "$0")/.."

runtime="${CONTAINER_RUNTIME:-$(command -v podman >/dev/null && echo podman || echo docker)}"
port="${SQLX_PREPARE_PORT:-55432}"
name="sqlx-prepare-$$"

"$runtime" run -d --rm --name "$name" -e POSTGRES_PASSWORD=postgres -p "127.0.0.1:${port}:5432" \
  docker.io/library/postgres:19.0@sha256:a3b48114862b375a73475637947e96ac529f8833eb805f85e9b3c7257e5f03e8 >/dev/null
trap '"$runtime" stop "$name" >/dev/null' EXIT

export PGPASSWORD=postgres
for _ in $(seq 1 60); do
  pg_isready -h 127.0.0.1 -p "$port" -U postgres -q && break
  sleep 1
done
for file in migrations/*.sql; do
  psql -h 127.0.0.1 -p "$port" -U postgres -q -v ON_ERROR_STOP=1 -f "$file"
done

rm -rf .sqlx
mkdir -p .sqlx
# マクロを必ず再展開させるため、この crate だけビルド成果物を消す
cargo clean -p app
DATABASE_URL="postgres://postgres:postgres@127.0.0.1:${port}/postgres" \
  SQLX_OFFLINE=false \
  SQLX_OFFLINE_DIR="$PWD/.sqlx" \
  cargo check --all-targets --quiet

echo "updated: $(find .sqlx -name 'query-*.json' | wc -l) queries in .sqlx/"
