//! セキュリティのミドルウェア (Java 版 SecurityConfig の SecurityFilterChain 相当)。
//!
//! 処理順 (Spring のフィルターの順序と同じ):
//! 1. セッションの読み込み (Cookie JSESSIONID)
//! 2. CSRF トークンの用意 (Cookie に無ければ作って応答で Set-Cookie)
//! 3. CSRF 検証 → 失敗なら 403
//! 4. 認証 (ログイン以外) → 未認証なら 401 (条件によってはユーザーなしのセッションを作る)
//! 5. URL レベルの認可 (/api/v1/users/** は ADMIN・MANAGER) → 権限不足なら 403
//! 6. ハンドラーへ
//!
//! すべての応答にセキュリティヘッダーを付ける。

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;

use crate::exception::{ErrorCode, json_error_with_charset};
use crate::model::dto::error_response::ErrorResponse;
use crate::model::enums::UserRole;
use crate::security::auth::{CurrentSession, CurrentUser};
use crate::security::session::{SESSION_COOKIE, session_cookie};
use crate::security::{csrf, headers, request_cache};
use crate::state::AppState;

const LOGIN_PATH: &str = "/api/v1/auth/login";
const USERS_PATH: &str = "/api/v1/users";

pub async fn security_filter(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let method = request.method().clone();

    // 1. セッション
    let (session_id, user) = match csrf::cookie_value(request.headers(), SESSION_COOKIE)
        .and_then(|id| state.sessions.get(&id).map(|user| (id, user)))
    {
        Some((id, user)) => (Some(id), user),
        None => (None, None),
    };
    let mut new_session_id = None;

    // 2. CSRF トークン
    let (csrf_token, new_csrf_token) = match csrf::cookie_value(request.headers(), csrf::CSRF_COOKIE) {
        Some(token) => (token, None),
        None => {
            let token = csrf::new_token();
            (token.clone(), Some(token))
        }
    };

    let mut response = if csrf::requires_protection(&method, &path)
        && !csrf::is_valid(request.headers(), request.uri(), &csrf_token)
    {
        // 3. CSRF 検証の失敗
        forbidden()
    } else if path != LOGIN_PATH && user.is_none() {
        // 4. 未認証
        if session_id.is_none() && request_cache::should_save_request(&method, &path, request.headers()) {
            new_session_id = Some(state.sessions.create(None));
        }
        json_error_with_charset(
            StatusCode::UNAUTHORIZED,
            &ErrorResponse::of(ErrorCode::Unauthorized.code(), ErrorCode::Unauthorized.message()),
        )
    } else if is_users_path(&path)
        && !user
            .as_ref()
            .is_some_and(|u| matches!(u.role, UserRole::Admin | UserRole::Manager))
    {
        // 5. URL レベルの認可
        forbidden()
    } else {
        request.extensions_mut().insert(CurrentSession { id: session_id });
        if let Some(user) = user {
            request.extensions_mut().insert(CurrentUser(user));
        }
        next.run(request).await
    };

    let response_headers = response.headers_mut();
    if let Some(token) = new_csrf_token {
        // Java 版と同じく XSRF-TOKEN を先頭にする (ハンドラーが付けた JSESSIONID はその後)
        let from_handler: Vec<_> = response_headers.get_all(header::SET_COOKIE).iter().cloned().collect();
        response_headers.remove(header::SET_COOKIE);
        response_headers.append(header::SET_COOKIE, csrf::token_cookie(&token));
        for cookie in from_handler {
            response_headers.append(header::SET_COOKIE, cookie);
        }
    }
    if let Some(id) = new_session_id {
        response_headers.append(
            header::SET_COOKIE,
            session_cookie(&id, state.config.session.cookie_secure),
        );
    }
    headers::apply(response_headers);
    response
}

fn forbidden() -> Response {
    json_error_with_charset(
        StatusCode::FORBIDDEN,
        &ErrorResponse::of(ErrorCode::Forbidden.code(), ErrorCode::Forbidden.message()),
    )
}

/// `requestMatchers("/api/v1/users/**")`
fn is_users_path(path: &str) -> bool {
    path == USERS_PATH || path.starts_with("/api/v1/users/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_path_matching() {
        assert!(is_users_path("/api/v1/users"));
        assert!(is_users_path("/api/v1/users/1"));
        assert!(is_users_path("/api/v1/users/"));
        assert!(!is_users_path("/api/v1/usersx"));
        assert!(!is_users_path("/api/v1/auth/me"));
    }

    mod chain {
        use std::sync::Arc;

        use axum::Router;
        use axum::body::{Body, to_bytes};
        use axum::http::{HeaderMap, Method, Request};
        use axum::routing::{get, post};
        use tower::ServiceExt;

        use super::*;
        use crate::exception::AppError;
        use crate::security::auth::require_any_role;
        use crate::test_support::fake_user_store::FakeUserStore;
        use crate::test_support::{fixtures, state_with_store};

        /// セキュリティ層の動作確認用のダミーのルート
        fn app(state: &AppState) -> Router {
            let routes = Router::new()
                .route(
                    "/api/v1/auth/me",
                    get(|session: CurrentSession, request: axum::extract::Request| async move {
                        let user = request.extensions().get::<CurrentUser>().cloned();
                        format!(
                            "{}|{}",
                            user.map_or("anonymous".to_owned(), |u| u.0.username),
                            session.id.is_some()
                        )
                    }),
                )
                .route("/api/v1/auth/login", post(|| async { "login" }))
                .route("/api/v1/auth/logout", post(|| async { StatusCode::NO_CONTENT }))
                .route("/api/v1/users", get(|| async { "users" }))
                .route(
                    "/api/v1/users/admin-only",
                    post(|user: CurrentUser| async move {
                        require_any_role(&user, &[UserRole::Admin])?;
                        Ok::<_, AppError>("admin")
                    }),
                );
            crate::with_layers(routes, state.clone())
        }

        /// Java 版を観察した dev プロファイルと同じく、セッション Cookie に Secure を付けない状態
        fn state() -> AppState {
            let mut config = crate::test_support::test_config();
            config.session.cookie_secure = false;
            let pool = crate::test_support::lazy_pool(&config);
            AppState::with_repositories(
                config,
                pool,
                Arc::new(FakeUserStore::default()),
                Arc::new(crate::test_support::fake_batch_repository::FakeBatchRepository::default()),
            )
        }

        /// ログイン済みのセッションを作り、その Cookie ヘッダーの値を返す
        fn login_cookie(state: &AppState, role: UserRole) -> String {
            let id = state.sessions.create(Some(fixtures::user("alice", role)));
            format!("JSESSIONID={id}; XSRF-TOKEN=tok")
        }

        async fn send(state: &AppState, method: Method, uri: &str, headers: &[(&str, &str)]) -> Response {
            let mut request = Request::builder().method(method).uri(uri);
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            app(state).oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
        }

        fn set_cookies(headers: &HeaderMap) -> Vec<String> {
            headers
                .get_all(header::SET_COOKIE)
                .iter()
                .map(|v| v.to_str().unwrap().to_owned())
                .collect()
        }

        async fn body(response: Response) -> String {
            String::from_utf8(to_bytes(response.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
        }

        fn assert_security_headers(headers: &HeaderMap) {
            assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
            assert_eq!(headers[header::REFERRER_POLICY], "strict-origin-when-cross-origin");
            assert_eq!(
                headers[header::CONTENT_SECURITY_POLICY],
                "default-src 'none'; frame-ancestors 'none'"
            );
        }

        async fn assert_error(response: Response, status: StatusCode, code: &str, content_type: &str) {
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()[header::CONTENT_TYPE], content_type);
            let json: serde_json::Value = serde_json::from_str(&body(response).await).unwrap();
            assert_eq!(json["code"], code);
        }

        #[tokio::test]
        async fn unauthenticated_get_with_any_accept_creates_session() {
            let state = state();
            let response = send(&state, Method::GET, "/api/v1/auth/me", &[("Accept", "*/*")]).await;
            let cookies = set_cookies(response.headers());
            assert_eq!(cookies.len(), 2, "{cookies:?}");
            assert!(cookies[0].starts_with("XSRF-TOKEN=") && cookies[0].ends_with("; Path=/"));
            assert!(cookies[1].starts_with("JSESSIONID=") && cookies[1].ends_with("; Path=/; HttpOnly; SameSite=Lax"));
            assert_security_headers(response.headers());
            assert_error(
                response,
                StatusCode::UNAUTHORIZED,
                "UNAUTHORIZED",
                "application/json;charset=UTF-8",
            )
            .await;

            // 作られたのはユーザーなしのセッションで、再度アクセスしても 401 (新しいセッションは作らない)
            let session = cookies[1].split(';').next().unwrap().to_owned();
            let again = send(&state, Method::GET, "/api/v1/auth/me", &[("Cookie", &session)]).await;
            assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
            assert!(
                set_cookies(again.headers())
                    .iter()
                    .all(|c| !c.starts_with("JSESSIONID"))
            );
        }

        #[tokio::test]
        async fn unauthenticated_json_request_does_not_create_session() {
            let state = state();
            let response = send(
                &state,
                Method::GET,
                "/api/v1/auth/me",
                &[("Accept", "application/json"), ("Cookie", "XSRF-TOKEN=tok")],
            )
            .await;
            assert!(set_cookies(response.headers()).is_empty());
            assert_error(
                response,
                StatusCode::UNAUTHORIZED,
                "UNAUTHORIZED",
                "application/json;charset=UTF-8",
            )
            .await;
        }

        #[tokio::test]
        async fn unknown_or_expired_session_is_unauthenticated() {
            let state = state();
            let response = send(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("Cookie", "JSESSIONID=UNKNOWN")],
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert!(
                set_cookies(response.headers())
                    .iter()
                    .any(|c| c.starts_with("JSESSIONID="))
            );
        }

        #[tokio::test]
        async fn csrf_is_checked_before_authentication() {
            let state = state();
            let response = send(&state, Method::POST, "/api/v1/auth/logout", &[]).await;
            let cookies = set_cookies(response.headers());
            assert_eq!(cookies.len(), 1);
            assert!(cookies[0].starts_with("XSRF-TOKEN="));
            assert_error(
                response,
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "application/json;charset=UTF-8",
            )
            .await;
        }

        #[tokio::test]
        async fn login_is_exempt_from_csrf_and_authentication() {
            let state = state();
            let response = send(&state, Method::POST, "/api/v1/auth/login", &[]).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(set_cookies(response.headers()).len(), 1);
            assert_security_headers(response.headers());
            assert_eq!(body(response).await, "login");
        }

        #[tokio::test]
        async fn authenticated_request_reaches_handler_without_new_cookies() {
            let state = state();
            let cookie = login_cookie(&state, UserRole::User);
            let response = send(&state, Method::GET, "/api/v1/auth/me", &[("Cookie", &cookie)]).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert!(set_cookies(response.headers()).is_empty());
            assert_security_headers(response.headers());
            assert_eq!(body(response).await, "alice|true");
        }

        #[tokio::test]
        async fn csrf_token_must_match_cookie() {
            let state = state();
            let cookie = login_cookie(&state, UserRole::User);
            let ok = send(
                &state,
                Method::POST,
                "/api/v1/auth/logout",
                &[("Cookie", &cookie), ("X-XSRF-TOKEN", "tok")],
            )
            .await;
            assert_eq!(ok.status(), StatusCode::NO_CONTENT);
            let by_query = send(
                &state,
                Method::POST,
                "/api/v1/auth/logout?_csrf=tok",
                &[("Cookie", &cookie)],
            )
            .await;
            assert_eq!(by_query.status(), StatusCode::NO_CONTENT);
            let wrong = send(
                &state,
                Method::POST,
                "/api/v1/auth/logout",
                &[("Cookie", &cookie), ("X-XSRF-TOKEN", "other")],
            )
            .await;
            assert_error(
                wrong,
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "application/json;charset=UTF-8",
            )
            .await;
        }

        #[tokio::test]
        async fn users_path_requires_admin_or_manager() {
            let state = state();
            let user_cookie = login_cookie(&state, UserRole::User);
            let response = send(&state, Method::GET, "/api/v1/users", &[("Cookie", &user_cookie)]).await;
            assert_error(
                response,
                StatusCode::FORBIDDEN,
                "FORBIDDEN",
                "application/json;charset=UTF-8",
            )
            .await;
            for role in [UserRole::Admin, UserRole::Manager] {
                let cookie = login_cookie(&state, role);
                let response = send(&state, Method::GET, "/api/v1/users", &[("Cookie", &cookie)]).await;
                assert_eq!(response.status(), StatusCode::OK, "{role:?}");
            }
        }

        #[tokio::test]
        async fn method_level_denial_has_no_charset() {
            let state = state();
            let cookie = login_cookie(&state, UserRole::Manager);
            let headers = [("Cookie", cookie.as_str()), ("X-XSRF-TOKEN", "tok")];
            let response = send(&state, Method::POST, "/api/v1/users/admin-only", &headers).await;
            assert_error(response, StatusCode::FORBIDDEN, "FORBIDDEN", "application/json").await;
            let admin = login_cookie(&state, UserRole::Admin);
            let headers = [("Cookie", admin.as_str()), ("X-XSRF-TOKEN", "tok")];
            let response = send(&state, Method::POST, "/api/v1/users/admin-only", &headers).await;
            assert_eq!(response.status(), StatusCode::OK);
        }

        #[tokio::test]
        async fn secure_session_cookie_when_configured() {
            // test プロファイルの既定値 (本番と同じ) は Secure 付き
            let state = state_with_store(Arc::new(FakeUserStore::default()));
            let response = send(&state, Method::GET, "/api/v1/auth/me", &[]).await;
            assert!(
                set_cookies(response.headers())
                    .iter()
                    .any(|c| c.ends_with("; Path=/; Secure; HttpOnly; SameSite=Lax"))
            );
        }
    }
}
