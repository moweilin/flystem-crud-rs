//! Axum 认证提取器与开箱即用路由（`/login`、`/logout`、`/me`、`/change-password`、`/users`、`/roles`）。

use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use flystem_auth::service::{self, AuthUser, CreateUserInput, LoginResponse};
use flystem_auth::AuthSecurityPolicy;
use sea_orm::DatabaseConnection;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::ApiError;

/// 认证运行时状态，供业务 `AppState` 组合并通过 [`HasAuthState`] 暴露。
#[derive(Clone)]
pub struct AuthState {
    pub db: DatabaseConnection,
    pub policy: AuthSecurityPolicy,
    /// `true` 时 [`OptionalActor`] 强制要求有效 Bearer 会话；`false` 时匿名放行，有令牌则自动提取操作人 ID。
    pub auth_required: bool,
}

impl AuthState {
    pub fn new(db: DatabaseConnection, policy: AuthSecurityPolicy, auth_required: bool) -> Self {
        Self {
            db,
            policy,
            auth_required,
        }
    }

    /// 从环境变量加载安全策略与 `FLYSTEM_AUTH_REQUIRED`（默认 `true`）。
    pub fn from_env(db: DatabaseConnection) -> Self {
        let auth_required = std::env::var("FLYSTEM_AUTH_REQUIRED")
            .map(|v| matches!(v.as_str(), "1" | "true" | "TRUE"))
            .unwrap_or(true);
        Self {
            db,
            policy: AuthSecurityPolicy::from_env(),
            auth_required,
        }
    }
}

/// 业务 `AppState` 实现此 trait 后即可直接挂载 [`router`] 并使用 [`CurrentUser`] / [`OptionalActor`] 提取器。
pub trait HasAuthState {
    fn auth_state(&self) -> AuthState;
}

impl HasAuthState for AuthState {
    fn auth_state(&self) -> AuthState {
        self.clone()
    }
}

/// 供 `flystem-codegen` 生成的 CRUD `handler` 使用的最小状态约束（任意实现 [`HasAuthState`] 的状态自动满足）。
pub trait HasCrudState: HasAuthState {
    fn crud_db(&self) -> DatabaseConnection {
        self.auth_state().db
    }
}

impl<T: HasAuthState> HasCrudState for T {}

/// 从 `Authorization: Bearer <token>` 请求头提取令牌。
pub fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 强认证提取器：必须携带有效 Bearer 会话令牌，否则返回 `401 Unauthorized`。
#[derive(Debug, Clone)]
pub struct CurrentUser(pub AuthUser);

impl CurrentUser {
    /// 断言当前用户拥有指定权限码（`admin` / `*` 自动放行），否则返回 `403 Forbidden`。
    pub fn require_permission(&self, perm: &str) -> Result<(), ApiError> {
        if self.0.has_permission(perm) {
            Ok(())
        } else {
            Err(ApiError::forbidden(format!("缺少权限 `{perm}`")))
        }
    }

    pub fn is_admin(&self) -> bool {
        self.0.is_admin()
    }
}

impl<S> FromRequestParts<S> for CurrentUser
where
    S: HasAuthState + Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth = state.auth_state();
        let token = extract_bearer_token(&parts.headers)
            .ok_or_else(|| ApiError::unauthorized("缺少认证令牌 (Authorization: Bearer <token>)"))?;
        let user = service::authenticate_token(&auth.db, &auth.policy, token)
            .await?
            .ok_or_else(|| ApiError::unauthorized("登录会话无效或已过期"))?;
        Ok(Self(user))
    }
}

/// 面向生成 CRUD 接口的认证与权限提取器：
/// - `auth_required == true` 时强制校验 Bearer 令牌（401）与 RBAC 权限码（403）；
/// - `auth_required == false` 时放行匿名访问（若携带有效令牌仍会解析用户并回填操作人审计列）。
#[derive(Debug, Clone)]
pub struct CrudAuth {
    pub user: Option<AuthUser>,
    pub auth_required: bool,
}

impl CrudAuth {
    pub fn require_permission(&self, perm: &str) -> Result<(), ApiError> {
        if !self.auth_required {
            return Ok(());
        }
        let user = self
            .user
            .as_ref()
            .ok_or_else(|| ApiError::unauthorized("缺少认证令牌或登录会话已过期"))?;
        if user.has_permission(perm) {
            Ok(())
        } else {
            Err(ApiError::forbidden(format!("缺少权限 `{perm}`")))
        }
    }

    pub fn has_permission(&self, perm: &str) -> bool {
        if !self.auth_required {
            return true;
        }
        self.user.as_ref().is_some_and(|u| u.has_permission(perm))
    }

    pub fn actor_id(&self) -> Option<Uuid> {
        self.user.as_ref().map(|u| u.user.id)
    }

    pub fn is_admin(&self) -> bool {
        self.user.as_ref().is_some_and(|u| u.is_admin())
    }
}

impl<S> FromRequestParts<S> for CrudAuth
where
    S: HasAuthState + Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth = state.auth_state();
        let mut resolved = None;
        if let Some(token) = extract_bearer_token(&parts.headers) {
            if let Ok(Some(user)) =
                service::authenticate_token(&auth.db, &auth.policy, token).await
            {
                resolved = Some(user);
            }
        }
        Ok(Self {
            user: resolved,
            auth_required: auth.auth_required,
        })
    }
}

/// 可选认证用户提取器（不强制 401，适用于聚合 `GET /api/_meta` 按权限过滤可见实体）。
#[derive(Debug, Clone)]
pub struct OptionalUser(pub Option<AuthUser>);

impl OptionalUser {
    pub fn has_permission(&self, perm: &str) -> bool {
        self.0.as_ref().is_some_and(|u| u.has_permission(perm))
    }

    pub fn is_admin(&self) -> bool {
        self.0.as_ref().is_some_and(|u| u.is_admin())
    }
}

impl<S> FromRequestParts<S> for OptionalUser
where
    S: HasAuthState + Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth = state.auth_state();
        if let Some(token) = extract_bearer_token(&parts.headers) {
            if let Ok(Some(user)) =
                service::authenticate_token(&auth.db, &auth.policy, token).await
            {
                return Ok(Self(Some(user)));
            }
        }
        Ok(Self(None))
    }
}

/// 可选/可配置操作人 ID 提取器：
/// - `auth_required == true` 时等价于强认证并返回 `Some(user.id)`；
/// - `auth_required == false` 时若带有效 Bearer 令牌则返回 `Some(user.id)` 写入审计列，否则返回 `None`。
#[derive(Debug, Clone, Copy)]
pub struct OptionalActor(pub Option<Uuid>);

impl<S> FromRequestParts<S> for OptionalActor
where
    S: HasAuthState + Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth = state.auth_state();
        if auth.auth_required {
            let CurrentUser(user) = CurrentUser::from_request_parts(parts, state).await?;
            return Ok(Self(Some(user.user.id)));
        }
        if let Some(token) = extract_bearer_token(&parts.headers) {
            if let Ok(Some(user)) =
                service::authenticate_token(&auth.db, &auth.policy, token).await
            {
                return Ok(Self(Some(user.user.id)));
            }
        }
        Ok(Self(None))
    }
}

/// 统一认证中间件：当 `auth.auth_required == true` 时强制校验有效的 `Authorization: Bearer <token>`，
/// 否则直接放行。挂在业务 CRUD / API 路由上可确保未显式声明 `perm` 的接口也默认受登录保护。
pub async fn require_auth_middleware<S>(
    State(state): State<S>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, ApiError>
where
    S: HasAuthState,
{
    let auth = state.auth_state();
    if auth.auth_required {
        let token = extract_bearer_token(req.headers())
            .ok_or_else(|| ApiError::unauthorized("缺少认证令牌 (Authorization: Bearer <token>)"))?;
        let user = service::authenticate_token(&auth.db, &auth.policy, token).await?;
        if user.is_none() {
            return Err(ApiError::unauthorized("登录会话无效或已过期"));
        }
    }
    Ok(next.run(req).await)
}

/// 开箱即用的认证与 RBAC 路由，建议在业务侧 `.nest("/api/auth", flystem_axum::auth::router())`。
pub fn router<S>() -> Router<S>
where
    S: HasAuthState + Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/login", post(handle_login::<S>))
        .route("/logout", post(handle_logout::<S>))
        .route("/me", get(handle_me))
        .route("/change-password", post(handle_change_password::<S>))
        .route("/users", get(handle_list_users::<S>).post(handle_create_user::<S>))
        .route("/roles", get(handle_list_roles::<S>))
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
}

async fn handle_login<S: HasAuthState>(
    State(state): State<S>,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    let auth = state.auth_state();
    let ua = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let ip = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string());

    let resp = service::login(&auth.db, &auth.policy, &req.username, &req.password, ip, ua).await?;
    Ok(Json(resp))
}

async fn handle_logout<S: HasAuthState>(
    State(state): State<S>,
    headers: HeaderMap,
) -> Json<serde_json::Value> {
    let auth = state.auth_state();
    if let Some(token) = extract_bearer_token(&headers) {
        let _ = service::logout(&auth.db, token).await;
    }
    Json(serde_json::json!({ "ok": true }))
}

async fn handle_me(CurrentUser(user): CurrentUser) -> Json<AuthUser> {
    Json(user)
}

#[derive(Deserialize)]
struct ChangePasswordRequest {
    old_password: String,
    new_password: String,
}

async fn handle_change_password<S: HasAuthState>(
    State(state): State<S>,
    CurrentUser(user): CurrentUser,
    Json(req): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let auth = state.auth_state();
    service::change_password(
        &auth.db,
        &auth.policy,
        &user,
        &req.old_password,
        &req.new_password,
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn handle_list_users<S: HasAuthState>(
    State(state): State<S>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<flystem_auth::entity::user::Model>>, ApiError> {
    if !user.is_admin() {
        return Err(ApiError::forbidden("仅管理员可查看用户列表"));
    }
    let auth = state.auth_state();
    let users = service::list_users(&auth.db).await?;
    Ok(Json(users))
}

async fn handle_create_user<S: HasAuthState>(
    State(state): State<S>,
    CurrentUser(user): CurrentUser,
    Json(input): Json<CreateUserInput>,
) -> Result<(StatusCode, Json<flystem_auth::entity::user::Model>), ApiError> {
    if !user.is_admin() {
        return Err(ApiError::forbidden("仅管理员可创建用户"));
    }
    let auth = state.auth_state();
    let created = service::create_user(&auth.db, &auth.policy, user.user.id, input).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn handle_list_roles<S: HasAuthState>(
    State(state): State<S>,
    CurrentUser(_user): CurrentUser,
) -> Result<Json<Vec<flystem_auth::entity::role::Model>>, ApiError> {
    let auth = state.auth_state();
    let roles = service::list_roles(&auth.db).await?;
    Ok(Json(roles))
}
