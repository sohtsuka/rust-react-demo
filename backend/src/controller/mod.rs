//! REST API のハンドラーとルーティング (Java 版 controller パッケージ + Spring MVC のディスパッチ相当)。

pub mod auth;
pub mod online_batch;
pub mod params;
pub mod user;

use axum::Router;
use axum::handler::Handler;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, any, get, post};

use crate::exception::AppError;
use crate::state::AppState;
use crate::web::rate_limit::rate_limit;

/// 全ルート。未知のパスは 500、未対応のメソッドは 405 (いずれも Java 版の GlobalExceptionHandler と同じ)。
pub fn routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/auth/login",
            // レート制限は Java 版の HandlerInterceptor と同じく、ハンドラーが決まった後・本文の解析より前に
            // 判定する (未対応メソッドの 405 は対象外)
            java_methods(
                post(auth::login.layer(middleware::from_fn_with_state(state.clone(), rate_limit)))
                    .options(options("POST,OPTIONS")),
            ),
        )
        .route(
            "/api/v1/auth/logout",
            java_methods(post(auth::logout).options(options("POST,OPTIONS"))),
        )
        .route(
            "/api/v1/auth/me",
            java_methods(get(auth::me).options(options("GET,HEAD,OPTIONS"))),
        )
        .route(
            "/api/v1/users",
            java_methods(
                get(user::list)
                    .post(user::create)
                    .options(options("POST,GET,HEAD,OPTIONS")),
            ),
        )
        .route(
            "/api/v1/users/{id}",
            java_methods(
                get(user::get)
                    .put(user::update)
                    .delete(user::delete)
                    .options(options("GET,HEAD,DELETE,PUT,OPTIONS")),
            ),
        )
        .route(
            "/api/v1/online-batch-jobs",
            java_methods(
                get(online_batch::list)
                    .post(online_batch::start)
                    .options(options("GET,HEAD,POST,OPTIONS")),
            ),
        )
        .route(
            "/api/v1/online-batch-jobs/{id}",
            java_methods(get(online_batch::get).options(options("GET,HEAD,OPTIONS"))),
        )
        .fallback(not_found)
}

/// 未対応のメソッドを 405 にする。Java 版の 405 は GlobalExceptionHandler が応答を作るため
/// Allow ヘッダーが付かない。axum は `any` を merge したルートには Allow を付けないため、この形にする。
fn java_methods(router: MethodRouter<AppState>) -> MethodRouter<AppState> {
    router.merge(any(method_not_allowed))
}

/// Spring MVC の既定の OPTIONS 応答 (200、本文なし、Allow ヘッダー)。
fn options(allow: &'static str) -> impl Fn() -> std::future::Ready<Response> + Clone + Send + Sync + 'static {
    move || {
        let mut response = StatusCode::OK.into_response();
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static(allow));
        std::future::ready(response)
    }
}

/// 405。
async fn method_not_allowed() -> AppError {
    AppError::MethodNotAllowed
}

/// 未知のパス。Spring は静的リソースを探して NoResourceFoundException を投げ、
/// GlobalExceptionHandler の Exception ハンドラーが 500 にする。
async fn not_found(uri: axum::http::Uri) -> AppError {
    AppError::internal(format!("No static resource {}.", uri.path().trim_start_matches('/')))
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use crate::test_support::api::TestApp;

    #[tokio::test]
    async fn unknown_paths_are_500_when_authenticated() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        for path in ["/api/v1/unknown", "/api/v1/auth/me/", "/"] {
            let response = app.send(Method::GET, path, Some(&cookie), None).await;
            assert_eq!(response.status, 500, "{path}");
            assert_eq!(response.json()["code"], "INTERNAL_SERVER_ERROR");
        }
        // 未認証なら 401 (セキュリティが先)
        let response = app.send(Method::GET, "/api/v1/unknown", None, None).await;
        assert_eq!(response.status, 401);
    }

    #[tokio::test]
    async fn unsupported_methods_are_405_without_allow_header() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        for (method, path) in [
            (Method::PUT, "/api/v1/auth/me"),
            (Method::PATCH, "/api/v1/users/1"),
            (Method::DELETE, "/api/v1/users"),
            (Method::GET, "/api/v1/auth/logout"),
        ] {
            let response = app.send(method.clone(), path, Some(&cookie), None).await;
            assert_eq!(response.status, 405, "{method} {path}");
            assert_eq!(response.json()["code"], "METHOD_NOT_ALLOWED");
            assert_eq!(response.content_type(), Some("application/json"));
            assert_eq!(response.headers.get("allow"), None);
        }
    }

    #[tokio::test]
    async fn options_returns_allow_header() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        for (path, allow) in [
            ("/api/v1/users", "POST,GET,HEAD,OPTIONS"),
            ("/api/v1/users/1", "GET,HEAD,DELETE,PUT,OPTIONS"),
            ("/api/v1/users/abc", "GET,HEAD,DELETE,PUT,OPTIONS"),
            ("/api/v1/online-batch-jobs", "GET,HEAD,POST,OPTIONS"),
            ("/api/v1/online-batch-jobs/1", "GET,HEAD,OPTIONS"),
            ("/api/v1/auth/me", "GET,HEAD,OPTIONS"),
            ("/api/v1/auth/logout", "POST,OPTIONS"),
        ] {
            let response = app.send(Method::OPTIONS, path, Some(&cookie), None).await;
            assert_eq!(response.status, 200, "{path}");
            assert_eq!(response.headers["allow"], allow, "{path}");
            assert!(response.body.is_empty());
            assert_eq!(response.content_type(), None);
        }
        // ログインは未認証でも 200
        let login = app.send(Method::OPTIONS, "/api/v1/auth/login", None, None).await;
        assert_eq!(
            (login.status.as_u16(), login.headers["allow"].to_str().unwrap()),
            (200, "POST,OPTIONS")
        );
        let unknown = app.send(Method::OPTIONS, "/api/v1/unknown", Some(&cookie), None).await;
        assert_eq!(unknown.status, 500);
    }

    #[tokio::test]
    async fn head_is_served_for_get_routes() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        let response = app.send(Method::HEAD, "/api/v1/auth/me", Some(&cookie), None).await;
        assert_eq!(response.status, 200);
        assert!(response.body.is_empty());
    }
}
