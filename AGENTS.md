# Repository Guidelines

## Project Structure & Module Organization

This repository contains a Rust (axum + sqlx) API in `backend/` and a Vite React SPA in `frontend/`. It is a port of `spring-react-demo` that keeps the HTTP API, JSON shapes, cookies, DB schema and password hash format compatible; `MIGRATION_PLAN.md` records the decisions and the Java behaviour that is reproduced on purpose. Backend modules live in `backend/src` (`controller`, `service`, `repository`, `model`, `security`, `web`, `exception`, `util`, plus `config.rs`, `db.rs`, `state.rs`). SQL migrations are in `backend/migrations` and development seed data in `backend/testdata`. Frontend source is in `frontend/src`, grouped by `api`, `components`, `hooks`, `lib`, `pages`, `schemas`, and `types`; Vitest tests use `__tests__/` folders or `*.test.tsx`. Playwright E2E tests live in `frontend/e2e`. Local PostgreSQL is defined by `compose.yaml` (host port 5433).

## Build, Test, and Development Commands

- `nix develop`: enter the dev shell (Rust toolchain from `backend/rust-toolchain.toml`, cargo-llvm-cov, cargo-deny, cargo-audit, Node 26, pnpm 12, PostgreSQL client).
- `podman-compose up -d` or `docker compose up -d`: start the local PostgreSQL service from the repository root.
- `cd backend && APP_PROFILE=dev cargo run --bin app`: run the API on `localhost:8080`.
- `cd backend && cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings && cargo cov && cargo deny check && cargo audit`: run backend CI.
- `cd backend && ./scripts/sqlx-prepare.sh`: regenerate `.sqlx/` after changing SQL.
- `cd frontend && pnpm install --frozen-lockfile`, `pnpm dev`, `pnpm build`, `pnpm lint && pnpm test`, `pnpm e2e`: run frontend checks. Use Node.js 26 LTS and the pnpm version pinned in `package.json`.
- `cd frontend && pnpm mutation`: run StrykerJS locally. CI also runs it weekly.
- `docker compose -f compose.prod.yaml up -d --build --wait`: check the production stack at `https://localhost:9443` using a self-signed certificate and development credentials.

## Coding Style & Naming Conventions

Backend uses Rust 2024 edition, `rustfmt` (120 columns) and `clippy -D warnings` with the extra lints configured in `backend/Cargo.toml`. Services and repositories are traits with `*Impl` / `Pg*` implementations so tests can substitute fakes. Keep `util` free of dependencies on other modules; HTTP middleware and extractors belong in `web`. `tests/architecture.rs` enforces the layer rules and forbids module cycles.

Frontend uses TypeScript, React 19, oxlint, and pnpm. Use PascalCase for React components and pages, camelCase for functions and hooks, and keep shadcn-style UI primitives in `src/components/ui`.

## Testing Guidelines

Backend coverage is enforced at 100% for lines and regions (`cargo cov`); `src/main.rs`, `src/bin/` and `src/test_support/` are excluded. Unit tests use the in-memory fakes in `src/test_support/`; DB integration tests start PostgreSQL 18.7 with testcontainers (set `DOCKER_HOST` for Podman). In tests, avoid `assert!(matches!(..))` because the unmatched arm counts as an uncovered region. `tests/compat.rs` compares responses with the Java version when `COMPAT_JAVA_URL` and `COMPAT_RUST_URL` are set. Frontend tests use Vitest, Testing Library, MSW, and Playwright.

## Commit & Pull Request Guidelines

Use concise imperative subjects, often with Conventional Commit prefixes such as `ci:` or `fix(deps):`. Keep commits scoped. Pull requests should include a summary, linked issue when relevant, test commands run, and screenshots for UI changes.

## Security & Configuration Tips

Do not commit secrets. Dev defaults are in `backend/config/application-dev.toml`; production must set `APP_PEPPER` (the server refuses to start without it) and override database credentials. Behaviour that differs from Java on purpose is listed in `MIGRATION_PLAN.md` (known differences D1–D3).

Renovate uses the GitHub App configured with the repository variable `RENOVATE_APP_CLIENT_ID` and secret `RENOVATE_APP_PRIVATE_KEY`. Keep the deployment and validation versions in sync.
