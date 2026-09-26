//! ユーザー管理 API (Java 版 `UserController`)。
//! メソッドレベルの認可は Spring と同じく、パラメーター・本文の変換と検証の後に行う。

use axum::Json;
use axum::extract::State;
use axum::http::{StatusCode, Uri};

use crate::controller::params::{PathId, query_int};
use crate::exception::AppError;
use crate::model::dto::api_response::{ApiResponse, PagedResponse};
use crate::model::dto::user::{CreateUserRequest, UpdateUserRequest, UserResponse};
use crate::model::enums::UserRole;
use crate::security::auth::{CurrentUser, require_any_role};
use crate::state::AppState;
use crate::web::json_body::ValidatedJson;

const ADMIN: &[UserRole] = &[UserRole::Admin];
const ADMIN_OR_MANAGER: &[UserRole] = &[UserRole::Admin, UserRole::Manager];

/// `GET /api/v1/users?page=1&size=20`
pub async fn list(
    State(state): State<AppState>,
    user: CurrentUser,
    uri: Uri,
) -> Result<Json<PagedResponse<UserResponse>>, AppError> {
    let page = query_int(&uri, "page", 1)?;
    let size = query_int(&uri, "size", 20)?;
    require_any_role(&user, ADMIN_OR_MANAGER)?;
    Ok(Json(state.user_service.find_all(page, size).await?))
}

/// `GET /api/v1/users/{id}`
pub async fn get(
    State(state): State<AppState>,
    user: CurrentUser,
    PathId(id): PathId,
) -> Result<Json<ApiResponse<UserResponse>>, AppError> {
    require_any_role(&user, ADMIN_OR_MANAGER)?;
    Ok(Json(ApiResponse::of(state.user_service.find_by_id(id).await?)))
}

/// `POST /api/v1/users`
pub async fn create(
    State(state): State<AppState>,
    user: CurrentUser,
    ValidatedJson(request): ValidatedJson<CreateUserRequest>,
) -> Result<(StatusCode, Json<ApiResponse<UserResponse>>), AppError> {
    require_any_role(&user, ADMIN)?;
    let created = state.user_service.create(request).await?;
    Ok((StatusCode::CREATED, Json(ApiResponse::of(created))))
}

/// `PUT /api/v1/users/{id}`
pub async fn update(
    State(state): State<AppState>,
    user: CurrentUser,
    PathId(id): PathId,
    ValidatedJson(request): ValidatedJson<UpdateUserRequest>,
) -> Result<Json<ApiResponse<UserResponse>>, AppError> {
    require_any_role(&user, ADMIN)?;
    Ok(Json(ApiResponse::of(state.user_service.update(id, request).await?)))
}

/// `DELETE /api/v1/users/{id}`
pub async fn delete(
    State(state): State<AppState>,
    user: CurrentUser,
    PathId(id): PathId,
) -> Result<StatusCode, AppError> {
    require_any_role(&user, ADMIN)?;
    state.user_service.delete(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use crate::test_support::api::TestApp;

    const NEW_USER: &str = r#"{"username":"carol","email":"carol@example.com","password":"Password1!","role":"USER"}"#;

    #[tokio::test]
    async fn list_pages_users_for_admin_and_manager() {
        let app = TestApp::new();
        for username in ["admin", "manager"] {
            let cookie = app.login_cookie(username);
            let response = app
                .send(Method::GET, "/api/v1/users?page=1&size=2", Some(&cookie), None)
                .await;
            assert_eq!(response.status, 200);
            let json = response.json();
            assert_eq!(json["data"].as_array().unwrap().len(), 2);
            assert_eq!(
                json["pagination"],
                serde_json::json!({"page": 1, "size": 2, "totalElements": 3, "totalPages": 2})
            );
        }
        let cookie = app.login_cookie("admin");
        let defaults = app.send(Method::GET, "/api/v1/users", Some(&cookie), None).await;
        assert_eq!(defaults.json()["pagination"]["size"], 20);
        let size_zero = app.send(Method::GET, "/api/v1/users?size=0", Some(&cookie), None).await;
        assert_eq!(size_zero.json()["pagination"]["totalPages"], i32::MAX);
    }

    #[tokio::test]
    async fn list_errors() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        for query in ["?page=abc", "?size=1.0", "?page=0"] {
            let response = app
                .send(Method::GET, &format!("/api/v1/users{query}"), Some(&cookie), None)
                .await;
            assert_eq!(response.status, 500, "{query}");
        }
        // USER は URL レベルで拒否 (charset 付き)
        let user = app.login_cookie("user1");
        let response = app.send(Method::GET, "/api/v1/users", Some(&user), None).await;
        assert_eq!(response.status, 403);
        assert_eq!(response.content_type(), Some("application/json;charset=UTF-8"));
    }

    #[tokio::test]
    async fn get_user() {
        let app = TestApp::new();
        let cookie = app.login_cookie("manager");
        let response = app.send(Method::GET, "/api/v1/users/1", Some(&cookie), None).await;
        assert_eq!(
            (response.status.as_u16(), response.json()["data"]["username"].clone()),
            (200, "admin".into())
        );
        let missing = app.send(Method::GET, "/api/v1/users/99", Some(&cookie), None).await;
        assert_eq!(
            (missing.status.as_u16(), missing.json()["code"].clone()),
            (404, "USER_NOT_FOUND".into())
        );
        let invalid = app.send(Method::GET, "/api/v1/users/abc", Some(&cookie), None).await;
        assert_eq!(invalid.status, 500);
    }

    #[tokio::test]
    async fn create_user_as_admin() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        let response = app
            .send(Method::POST, "/api/v1/users", Some(&cookie), Some(NEW_USER))
            .await;
        assert_eq!(response.status, 201);
        assert_eq!(response.json()["data"]["username"], "carol");
        let duplicate = app
            .send(Method::POST, "/api/v1/users", Some(&cookie), Some(NEW_USER))
            .await;
        assert_eq!(
            (duplicate.status.as_u16(), duplicate.json()["code"].clone()),
            (409, "USERNAME_ALREADY_EXISTS".into())
        );
    }

    #[tokio::test]
    async fn manager_cannot_write_but_validation_comes_first() {
        let app = TestApp::new();
        let cookie = app.login_cookie("manager");
        let denied = app
            .send(Method::POST, "/api/v1/users", Some(&cookie), Some(NEW_USER))
            .await;
        assert_eq!(denied.status, 403);
        // メソッドレベルの 403 は charset なし
        assert_eq!(denied.content_type(), Some("application/json"));
        let invalid = app
            .send(
                Method::POST,
                "/api/v1/users",
                Some(&cookie),
                Some(r#"{"username":"a"}"#),
            )
            .await;
        assert_eq!(invalid.status, 400);
        let broken = app.send(Method::DELETE, "/api/v1/users/abc", Some(&cookie), None).await;
        assert_eq!(broken.status, 500);
        let delete = app.send(Method::DELETE, "/api/v1/users/99", Some(&cookie), None).await;
        assert_eq!(delete.status, 403);
        let update = app
            .send(Method::PUT, "/api/v1/users/1", Some(&cookie), Some("{}"))
            .await;
        assert_eq!(update.status, 403);
    }

    #[tokio::test]
    async fn update_and_delete_as_admin() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        let response = app
            .send(
                Method::PUT,
                "/api/v1/users/3",
                Some(&cookie),
                Some(r#"{"role":"MANAGER","enabled":"false"}"#),
            )
            .await;
        assert_eq!(response.status, 200);
        assert_eq!(
            (
                response.json()["data"]["role"].clone(),
                response.json()["data"]["enabled"].clone()
            ),
            ("MANAGER".into(), false.into())
        );
        let deleted = app.send(Method::DELETE, "/api/v1/users/3", Some(&cookie), None).await;
        assert_eq!(deleted.status, 204);
        assert!(deleted.body.is_empty());
        let again = app.send(Method::DELETE, "/api/v1/users/3", Some(&cookie), None).await;
        assert_eq!(again.status, 404);
        let missing = app
            .send(Method::PUT, "/api/v1/users/3", Some(&cookie), Some("{}"))
            .await;
        assert_eq!(missing.status, 404);
    }

    #[tokio::test]
    async fn service_errors_are_propagated() {
        let app = TestApp::new();
        let cookie = app.login_cookie("admin");
        app.store.fail_on("begin");
        for (method, uri, body) in [
            (Method::GET, "/api/v1/users", None),
            (Method::GET, "/api/v1/users/1", None),
            (Method::POST, "/api/v1/users", Some(NEW_USER)),
            (Method::PUT, "/api/v1/users/1", Some("{}")),
            (Method::DELETE, "/api/v1/users/1", None),
        ] {
            let response = app.send(method.clone(), uri, Some(&cookie), body).await;
            assert_eq!(response.status, 500, "{method} {uri}");
        }
    }

    #[tokio::test]
    async fn read_handlers_also_check_roles() {
        // URL レベルの認可で先に拒否されるため HTTP 経由では起きないが、Java 版と同じく
        // メソッドレベルでも ADMIN / MANAGER を確認している
        use axum::extract::State;

        use crate::controller::params::PathId;
        use crate::exception::AppError;
        use crate::model::enums::UserRole;
        use crate::security::auth::CurrentUser;
        use crate::test_support::fixtures::user;

        let app = TestApp::new();
        let current = || CurrentUser(user("user1", UserRole::User));
        let uri: axum::http::Uri = "/api/v1/users".parse().unwrap();
        assert_eq!(
            super::list(State(app.state.clone()), current(), uri).await.err(),
            Some(AppError::Forbidden)
        );
        assert_eq!(
            super::get(State(app.state.clone()), current(), PathId(1)).await.err(),
            Some(AppError::Forbidden)
        );
    }
}
