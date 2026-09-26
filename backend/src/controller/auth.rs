//! 認証 API (Java 版 `AuthController`)。

use axum::Json;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::exception::{AppError, ErrorCode};
use crate::model::dto::api_response::ApiResponse;
use crate::model::dto::auth::LoginRequest;
use crate::model::dto::user::UserResponse;
use crate::security::auth::{AuthError, CurrentSession, CurrentUser};
use crate::security::session::session_cookie;
use crate::state::AppState;
use crate::web::json_body::ValidatedJson;

/// `POST /api/v1/auth/login`
pub async fn login(
    State(state): State<AppState>,
    session: CurrentSession,
    ValidatedJson(request): ValidatedJson<LoginRequest>,
) -> Result<Response, AppError> {
    let user = match state.auth.authenticate(&request.username, &request.password).await {
        Ok(user) => user,
        Err(AuthError::Locked) => return Err(AppError::new(ErrorCode::AccountLocked)),
        Err(AuthError::Disabled) => return Err(AppError::new(ErrorCode::AccountDisabled)),
        Err(AuthError::BadCredentials) => {
            state.user_service.record_login_failure(&request.username).await?;
            return Err(AppError::new(ErrorCode::InvalidCredentials));
        }
        Err(AuthError::Database(error)) => return Err(error.into()),
    };

    // セッション固定攻撃対策: 旧セッションを破棄して新しいセッションを作る
    if let Some(old_id) = session.id {
        state.sessions.invalidate(&old_id);
    }
    let new_id = state.sessions.create(Some(user.clone()));
    let cookie = session_cookie(&new_id, state.config.session.cookie_secure);

    // Java 版はセッション作成後に失敗回数をリセットする。リセットに失敗しても (500 になるが)
    // セッションは作られており、Cookie も応答に付く
    let mut response = match state.user_service.reset_login_attempts(&request.username).await {
        Ok(()) => Json(ApiResponse::of(UserResponse::from(user))).into_response(),
        Err(error) => error.into_response(),
    };
    response.headers_mut().append(header::SET_COOKIE, cookie);
    Ok(response)
}

/// `POST /api/v1/auth/logout`
pub async fn logout(State(state): State<AppState>, session: CurrentSession) -> StatusCode {
    if let Some(id) = session.id {
        state.sessions.invalidate(&id);
    }
    StatusCode::NO_CONTENT
}

/// `GET /api/v1/auth/me` (ログイン時点のユーザー情報を返す)
pub async fn me(user: CurrentUser) -> Json<ApiResponse<UserResponse>> {
    Json(ApiResponse::of(UserResponse::from(user.0)))
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use crate::test_support::api::{PASSWORD, TestApp};

    fn login_body(username: &str, password: &str) -> String {
        format!(r#"{{"username":"{username}","password":"{password}"}}"#)
    }

    async fn login(app: &TestApp, username: &str, password: &str) -> crate::test_support::api::TestResponse {
        app.send(
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(&login_body(username, password)),
        )
        .await
    }

    #[tokio::test]
    async fn login_creates_session_and_returns_user() {
        let app = TestApp::new();
        let response = login(&app, "admin", PASSWORD).await;
        assert_eq!(response.status, 200);
        assert_eq!(response.content_type(), Some("application/json"));
        let json = response.json();
        assert_eq!(json["data"]["username"], "admin");
        assert_eq!(json["data"]["role"], "ADMIN");
        assert!(json["data"].get("password").is_none());
        // XSRF-TOKEN (リクエストに無かったため) → JSESSIONID の順
        let cookies = response.set_cookies();
        assert!(cookies[0].starts_with("XSRF-TOKEN="));
        assert!(cookies[1].starts_with("JSESSIONID=") && cookies[1].ends_with("; Path=/; HttpOnly; SameSite=Lax"));
        assert!(
            app.store
                .calls()
                .contains(&"reset_failed_login_attempts(admin)".to_owned())
        );

        // 発行されたセッションで /me が使える
        let session = cookies[1].split(';').next().unwrap().to_owned();
        let me = app.send(Method::GET, "/api/v1/auth/me", Some(&session), None).await;
        assert_eq!(me.status, 200);
        assert_eq!(me.json()["data"]["username"], "admin");
    }

    #[tokio::test]
    async fn login_replaces_existing_session() {
        let app = TestApp::new();
        let cookie = app.login_cookie("user1");
        let old_id = cookie
            .split(';')
            .next()
            .unwrap()
            .trim_start_matches("JSESSIONID=")
            .to_owned();
        let response = app
            .send(
                Method::POST,
                "/api/v1/auth/login",
                Some(&cookie),
                Some(&login_body("admin", PASSWORD)),
            )
            .await;
        assert_eq!(response.status, 200);
        // CSRF Cookie は送っているので作り直さない。セッションだけ新しくなる
        let cookies = response.set_cookies();
        assert_eq!(cookies.len(), 1);
        assert!(!cookies[0].contains(&old_id));
        assert_eq!(app.state.sessions.get(&old_id), None);
    }

    #[tokio::test]
    async fn wrong_password_records_failure() {
        let app = TestApp::new();
        let response = login(&app, "user1", "wrong").await;
        assert_eq!(response.status, 401);
        assert_eq!(response.json()["code"], "INVALID_CREDENTIALS");
        assert_eq!(response.content_type(), Some("application/json"));
        assert_eq!(app.store.user("user1").unwrap().failed_login_attempts, 1);
        assert!(response.set_cookies().iter().all(|c| !c.starts_with("JSESSIONID")));
    }

    #[tokio::test]
    async fn unknown_user_is_invalid_credentials_without_recording() {
        let app = TestApp::new();
        let response = login(&app, "nobody", PASSWORD).await;
        assert_eq!(response.json()["code"], "INVALID_CREDENTIALS");
        assert!(!app.store.calls().iter().any(|c| c.starts_with("increment")));
    }

    #[tokio::test]
    async fn locked_and_disabled_accounts() {
        // 10 回失敗するとロックされ、正しいパスワードでも ACCOUNT_LOCKED
        let app = TestApp::new();
        for _ in 0..10 {
            login(&app, "manager", "wrong").await;
        }
        let response = login(&app, "manager", PASSWORD).await;
        assert_eq!(
            (response.status.as_u16(), response.json()["code"].clone()),
            (401, "ACCOUNT_LOCKED".into())
        );

        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        app.send(
            Method::PUT,
            "/api/v1/users/3",
            Some(&cookie),
            Some(r#"{"enabled":false}"#),
        )
        .await;
        let response = login(&app, "user1", PASSWORD).await;
        assert_eq!(
            (response.status.as_u16(), response.json()["code"].clone()),
            (401, "ACCOUNT_DISABLED".into())
        );
    }

    #[tokio::test]
    async fn database_errors_are_500() {
        let app = TestApp::new();
        app.store.fail_on("find_by_username");
        assert_eq!(login(&app, "admin", PASSWORD).await.status, 500);

        let app = TestApp::new();
        app.store.fail_on("increment_failed_login_attempts");
        assert_eq!(login(&app, "admin", "wrong").await.status, 500);
    }

    #[tokio::test]
    async fn reset_failure_is_500_but_session_is_created() {
        let app = TestApp::new();
        app.store.fail_on("reset_failed_login_attempts");
        let response = login(&app, "admin", PASSWORD).await;
        assert_eq!(response.status, 500);
        assert!(response.set_cookies().iter().any(|c| c.starts_with("JSESSIONID=")));
    }

    #[tokio::test]
    async fn login_validation_and_rate_limit() {
        let app = TestApp::new();
        let response = app
            .send_with(
                Method::POST,
                "/api/v1/auth/login",
                None,
                Some("{}"),
                &[("Accept-Language", "en")],
            )
            .await;
        assert_eq!(response.status, 400);
        assert_eq!(response.json()["details"][0]["message"], "must not be blank");

        for _ in 0..59 {
            app.send(Method::POST, "/api/v1/auth/login", None, Some("{")).await;
        }
        let limited = app.send(Method::POST, "/api/v1/auth/login", None, Some("{")).await;
        assert_eq!(limited.status, 429);
        assert_eq!(limited.content_type(), Some("application/json;charset=UTF-8"));
        // GET はハンドラーが無いので 405 (レート制限の対象外)
        let get = app.send(Method::GET, "/api/v1/auth/login", None, None).await;
        assert_eq!(get.status, 405);
    }

    #[tokio::test]
    async fn logout_invalidates_session() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        let response = app.send(Method::POST, "/api/v1/auth/logout", Some(&cookie), None).await;
        assert_eq!(response.status, 204);
        assert_eq!(response.content_type(), None);
        assert!(response.body.is_empty());
        assert!(response.set_cookies().is_empty());
        let me = app.send(Method::GET, "/api/v1/auth/me", Some(&cookie), None).await;
        assert_eq!(me.status, 401);
    }

    #[tokio::test]
    async fn logout_with_anonymous_session() {
        // 未認証の GET で作られたユーザーなしのセッションでは 401 (ログアウトは認証が必要)
        let app = TestApp::new();
        let response = app
            .send(Method::POST, "/api/v1/auth/logout", Some("XSRF-TOKEN=tok"), None)
            .await;
        assert_eq!(response.status, 401);
    }

    #[tokio::test]
    async fn logout_without_session_id_is_no_content() {
        // 認証済みなら必ずセッションがあるため HTTP 経由では起きないが、ハンドラーとしては 204
        let app = TestApp::new();
        let status = super::logout(
            axum::extract::State(app.state.clone()),
            crate::security::auth::CurrentSession::default(),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::NO_CONTENT);
    }
}
