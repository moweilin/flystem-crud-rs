//! Axum 认证与权限提取器：
//! - **轻量权限层（零 `flystem-auth` 依赖，默认可用）**：`AuthState`、`HasAuthState`、`HasCrudState`、
//!   `CrudAuth`、`OptionalUser`、`OptionalActor`、`require_auth_middleware`，支持 FFI / 网关透传
//!   [`ForwardedPrincipal`] 校验权限，供模式 2 Java FFI 插件零冗余引入；
//! - **完整本地认证层（`feature = "auth"`）**：额外叠加 `flystem-auth` 会话查库、`/login`、`/logout`、
//!   `/me`、`/change-password`、`/users`、`/roles`、`/permissions` 路由与内置静态登录页。

use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
#[cfg(feature = "auth")]
use axum::http::{HeaderMap, HeaderValue, header};
#[cfg(feature = "auth")]
use axum::response::{Html, IntoResponse};
#[cfg(feature = "auth")]
use axum::routing::{get, post};
#[cfg(feature = "auth")]
use axum::{Json, Router};
#[cfg(feature = "auth")]
use flystem_auth::service::{self, AuthUser, CreateUserInput};
#[cfg(feature = "auth")]
use flystem_auth::AuthSecurityPolicy;
use flystem_seaorm_core::ForwardedPrincipal;
use sea_orm::DatabaseConnection;
#[cfg(feature = "auth")]
use serde::Deserialize;
use uuid::Uuid;

use crate::error::ApiError;

#[cfg(feature = "auth")]
crate::register_permissions! {
    "sys:user:read"   => ("sys", "查看用户列表"),
    "sys:user:create" => ("sys", "创建用户"),
    "sys:role:read"   => ("sys", "查看角色与权限目录"),
}

#[cfg(feature = "auth")]
fn auth_user_from_forwarded(fp: &ForwardedPrincipal) -> AuthUser {
    let now = chrono::Utc::now();
    let uid = fp.user_id_as_uuid().unwrap_or_else(Uuid::nil);
    let username = fp
        .username
        .clone()
        .or_else(|| fp.user_id.clone())
        .unwrap_or_default();
    let mut permissions = fp.permissions.clone();
    if fp.is_admin && !permissions.iter().any(|p| p == "*") {
        permissions.push("*".to_string());
    }
    let user = flystem_auth::entity::user::Model {
        id: uid,
        username: username.clone(),
        phone: None,
        email: None,
        display_name: username,
        password_hash: None,
        password_changed_at: None,
        must_change_password: false,
        source: "ffi".to_string(),
        failed_login_count: 0,
        failed_login_at: None,
        locked_until: None,
        last_login_at: None,
        last_login_ip: None,
        enabled: true,
        deleted_at: 0,
        created_at: now,
        created_by: None,
        updated_at: now,
        updated_by: None,
        version: 1,
    };
    AuthUser {
        user,
        roles: fp.roles.clone(),
        permissions,
    }
}

/// 认证运行时状态，供业务 `AppState` 组合并通过 [`HasAuthState`] 暴露。
#[derive(Clone)]
pub struct AuthState {
    pub db: DatabaseConnection,
    #[cfg(feature = "auth")]
    pub policy: AuthSecurityPolicy,
    /// `true` 时强制要求有效认证主体；`false` 时匿名放行，有主体时仍自动提取操作人 ID。
    pub auth_required: bool,
}

#[cfg(feature = "auth")]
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

#[cfg(not(feature = "auth"))]
impl AuthState {
    /// 轻量无 `flystem-auth` 依赖构造器（供 FFI / 网关透传 [`ForwardedPrincipal`] 模式使用）。
    pub fn new(db: DatabaseConnection, auth_required: bool) -> Self {
        Self { db, auth_required }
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

/// 浏览器 Session Cookie 名称（Bearer 优先，Cookie 回退，共用同一张 `auth_sessions` 会话表）。
#[cfg(feature = "auth")]
pub const SESSION_COOKIE_NAME: &str = "flystem_session";

/// 从 `Authorization: Bearer <token>` 请求头提取令牌；未携带时回退读取 `Cookie: flystem_session=<token>`。
#[cfg(feature = "auth")]
pub fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    if let Some(tok) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(tok);
    }
    extract_session_cookie(headers)
}

#[cfg(feature = "auth")]
fn extract_session_cookie(headers: &HeaderMap) -> Option<&str> {
    for raw in headers.get_all(header::COOKIE) {
        let Ok(cookie_str) = raw.to_str() else {
            continue;
        };
        for pair in cookie_str.split(';') {
            let trimmed = pair.trim();
            if let Some(val) = trimmed.strip_prefix(SESSION_COOKIE_NAME) {
                if let Some(tok) = val.trim_start().strip_prefix('=') {
                    let tok = tok.trim();
                    if !tok.is_empty() {
                        return Some(tok);
                    }
                }
            }
        }
    }
    None
}

/// 生成内置静态登录页路由（`GET <login_page_path>`），仅当 `AuthConfig::login_page_enabled == true` 时挂载。
#[cfg(feature = "auth")]
pub fn login_page_router(login_page_path: &str, auth_api_base: String, title: String) -> Router {
    login_page_router_with_origins(login_page_path, auth_api_base, title, &[])
}

/// 生成内置静态登录页路由，并透传允许 `?redirect=` 跨域跳转的 Origin 白名单。
#[cfg(feature = "auth")]
pub fn login_page_router_with_origins(
    login_page_path: &str,
    auth_api_base: String,
    title: String,
    allowed_redirect_origins: &[String],
) -> Router {
    login_page_router_with_options(
        login_page_path,
        flystem_auth::LoginPageOptions {
            auth_api_base,
            title,
            app_name: None,
            logo_url: None,
            css_url: None,
            custom_css: None,
            allowed_redirect_origins: allowed_redirect_origins.to_vec(),
        },
    )
}

/// 生成内置静态登录页路由，支持注入应用名、Logo 与跨域重定向白名单。
#[cfg(feature = "auth")]
pub fn login_page_router_with_options(
    login_page_path: &str,
    opts: flystem_auth::LoginPageOptions,
) -> Router {
    let path = {
        let trimmed = login_page_path.trim();
        if trimmed.is_empty() {
            "/login".to_string()
        } else if trimmed.starts_with('/') {
            trimmed.to_string()
        } else {
            format!("/{trimmed}")
        }
    };
    let html = flystem_auth::render_login_page_with_options(&opts);
    Router::new().route(&path, get(move || {
        let page = html.clone();
        async move { Html(page) }
    }))
}

/// 强认证提取器：必须携带有效 Bearer 会话令牌（或 `ForwardedPrincipal`），否则返回 `401 Unauthorized`。
#[cfg(feature = "auth")]
#[derive(Debug, Clone)]
pub struct CurrentUser(pub AuthUser);

#[cfg(feature = "auth")]
impl CurrentUser {
    /// 断言当前用户拥有指定权限码（支持 `*` / `<prefix>:*` / 中间段通配），否则返回 `403 Forbidden`。
    pub fn require_permission(&self, perm: &str) -> Result<(), ApiError> {
        if self.0.has_permission(perm) {
            Ok(())
        } else {
            Err(ApiError::forbidden(format!("缺少权限 `{perm}`")))
        }
    }

    /// 断言当前用户拥有任一指定权限码（OR），否则返回 `403 Forbidden`。
    pub fn require_any_permission(&self, perms: &[&str]) -> Result<(), ApiError> {
        if self.0.has_any_permission(perms) {
            Ok(())
        } else {
            Err(ApiError::forbidden(format!(
                "缺少任一所需权限 `{}`",
                perms.join(" | ")
            )))
        }
    }

    /// 断言当前用户同时拥有全部指定权限码（AND），否则返回 `403 Forbidden`。
    pub fn require_all_permissions(&self, perms: &[&str]) -> Result<(), ApiError> {
        if self.0.has_all_permissions(perms) {
            Ok(())
        } else {
            Err(ApiError::forbidden(format!(
                "缺少全部所需权限 `{}`",
                perms.join(" & ")
            )))
        }
    }

    pub fn is_admin(&self) -> bool {
        self.0.is_admin()
    }
}

#[cfg(feature = "auth")]
impl<S> FromRequestParts<S> for CurrentUser
where
    S: HasAuthState + Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        if let Some(fp) = parts.extensions.get::<ForwardedPrincipal>() {
            if fp.is_authenticated() {
                return Ok(Self(auth_user_from_forwarded(fp)));
            }
            return Err(ApiError::unauthorized("缺少登录用户信息或会话已过期"));
        }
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
    #[cfg(feature = "auth")]
    pub user: Option<AuthUser>,
    #[cfg(not(feature = "auth"))]
    pub principal: Option<ForwardedPrincipal>,
    pub auth_required: bool,
}

impl CrudAuth {
    pub fn require_permission(&self, perm: &str) -> Result<(), ApiError> {
        if !self.auth_required {
            return Ok(());
        }
        #[cfg(feature = "auth")]
        {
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
        #[cfg(not(feature = "auth"))]
        {
            let fp = self
                .principal
                .as_ref()
                .filter(|p| p.is_authenticated())
                .ok_or_else(|| ApiError::unauthorized("缺少登录用户信息或会话已过期"))?;
            if fp.has_permission(perm) {
                Ok(())
            } else {
                Err(ApiError::forbidden(format!("缺少权限 `{perm}`")))
            }
        }
    }

    pub fn require_any_permission(&self, perms: &[&str]) -> Result<(), ApiError> {
        if !self.auth_required {
            return Ok(());
        }
        #[cfg(feature = "auth")]
        {
            let user = self
                .user
                .as_ref()
                .ok_or_else(|| ApiError::unauthorized("缺少认证令牌或登录会话已过期"))?;
            if user.has_any_permission(perms) {
                Ok(())
            } else {
                Err(ApiError::forbidden(format!(
                    "缺少任一所需权限 `{}`",
                    perms.join(" | ")
                )))
            }
        }
        #[cfg(not(feature = "auth"))]
        {
            let fp = self
                .principal
                .as_ref()
                .filter(|p| p.is_authenticated())
                .ok_or_else(|| ApiError::unauthorized("缺少登录用户信息或会话已过期"))?;
            if fp.has_any_permission(perms) {
                Ok(())
            } else {
                Err(ApiError::forbidden(format!(
                    "缺少任一所需权限 `{}`",
                    perms.join(" | ")
                )))
            }
        }
    }

    pub fn require_all_permissions(&self, perms: &[&str]) -> Result<(), ApiError> {
        if !self.auth_required {
            return Ok(());
        }
        #[cfg(feature = "auth")]
        {
            let user = self
                .user
                .as_ref()
                .ok_or_else(|| ApiError::unauthorized("缺少认证令牌或登录会话已过期"))?;
            if user.has_all_permissions(perms) {
                Ok(())
            } else {
                Err(ApiError::forbidden(format!(
                    "缺少全部所需权限 `{}`",
                    perms.join(" & ")
                )))
            }
        }
        #[cfg(not(feature = "auth"))]
        {
            let fp = self
                .principal
                .as_ref()
                .filter(|p| p.is_authenticated())
                .ok_or_else(|| ApiError::unauthorized("缺少登录用户信息或会话已过期"))?;
            if fp.has_all_permissions(perms) {
                Ok(())
            } else {
                Err(ApiError::forbidden(format!(
                    "缺少全部所需权限 `{}`",
                    perms.join(" & ")
                )))
            }
        }
    }

    pub fn has_permission(&self, perm: &str) -> bool {
        if !self.auth_required {
            return true;
        }
        #[cfg(feature = "auth")]
        {
            self.user.as_ref().is_some_and(|u| u.has_permission(perm))
        }
        #[cfg(not(feature = "auth"))]
        {
            self.principal.as_ref().is_some_and(|p| p.has_permission(perm))
        }
    }

    pub fn actor_id(&self) -> Option<Uuid> {
        #[cfg(feature = "auth")]
        {
            self.user.as_ref().map(|u| u.user.id)
        }
        #[cfg(not(feature = "auth"))]
        {
            self.principal.as_ref().and_then(|p| p.user_id_as_uuid())
        }
    }

    pub fn is_admin(&self) -> bool {
        #[cfg(feature = "auth")]
        {
            self.user.as_ref().is_some_and(|u| u.is_admin())
        }
        #[cfg(not(feature = "auth"))]
        {
            self.principal.as_ref().is_some_and(|p| p.is_admin())
        }
    }
}

impl<S> FromRequestParts<S> for CrudAuth
where
    S: HasAuthState + Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        #[cfg(feature = "auth")]
        {
            if let Some(fp) = parts.extensions.get::<ForwardedPrincipal>() {
                return Ok(Self {
                    user: fp.is_authenticated().then(|| auth_user_from_forwarded(fp)),
                    auth_required: fp.auth_required,
                });
            }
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
        #[cfg(not(feature = "auth"))]
        {
            if let Some(fp) = parts.extensions.get::<ForwardedPrincipal>() {
                return Ok(Self {
                    principal: Some(fp.clone()),
                    auth_required: fp.auth_required,
                });
            }
            let auth = state.auth_state();
            Ok(Self {
                principal: None,
                auth_required: auth.auth_required,
            })
        }
    }
}

/// 可选认证用户提取器（不强制 401，适用于聚合 `GET /api/_meta` 按权限过滤可见实体）。
#[cfg(feature = "auth")]
#[derive(Debug, Clone)]
pub struct OptionalUser(pub Option<AuthUser>);

#[cfg(not(feature = "auth"))]
#[derive(Debug, Clone)]
pub struct OptionalUser(pub Option<ForwardedPrincipal>);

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
        #[cfg(feature = "auth")]
        {
            if let Some(fp) = parts.extensions.get::<ForwardedPrincipal>() {
                return Ok(Self(fp.is_authenticated().then(|| auth_user_from_forwarded(fp))));
            }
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
        #[cfg(not(feature = "auth"))]
        {
            let _ = state;
            Ok(Self(
                parts
                    .extensions
                    .get::<ForwardedPrincipal>()
                    .filter(|fp| fp.is_authenticated())
                    .cloned(),
            ))
        }
    }
}

/// 可选/可配置操作人 ID 提取器：
/// - `auth_required == true` 时等价于强认证并返回 `Some(user.id)`；
/// - `auth_required == false` 时若带有效主体则返回 `Some(user.id)` 写入审计列，否则返回 `None`。
#[derive(Debug, Clone, Copy)]
pub struct OptionalActor(pub Option<Uuid>);

impl<S> FromRequestParts<S> for OptionalActor
where
    S: HasAuthState + Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        if let Some(fp) = parts.extensions.get::<ForwardedPrincipal>() {
            if fp.auth_required && !fp.is_authenticated() {
                return Err(ApiError::unauthorized("缺少登录用户信息或会话已过期"));
            }
            return Ok(Self(fp.user_id_as_uuid()));
        }
        let auth = state.auth_state();
        #[cfg(feature = "auth")]
        {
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
        #[cfg(not(feature = "auth"))]
        {
            if auth.auth_required {
                return Err(ApiError::unauthorized("缺少登录用户信息或会话已过期"));
            }
            Ok(Self(None))
        }
    }
}

/// 统一认证中间件：当 `auth.auth_required == true` 时强制校验有效认证主体，否则直接放行。
/// 挂在业务 CRUD / API 路由上可确保未显式声明 `perm` 的接口也默认受登录保护。
pub async fn require_auth_middleware<S>(
    State(state): State<S>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, ApiError>
where
    S: HasAuthState,
{
    if let Some(fp) = req.extensions().get::<ForwardedPrincipal>() {
        if fp.auth_required && !fp.is_authenticated() {
            return Err(ApiError::unauthorized("缺少登录用户信息或会话已过期"));
        }
        return Ok(next.run(req).await);
    }
    let auth = state.auth_state();
    #[cfg(feature = "auth")]
    {
        if auth.auth_required {
            let token = extract_bearer_token(req.headers())
                .ok_or_else(|| ApiError::unauthorized("缺少认证令牌 (Authorization: Bearer <token>)"))?;
            let user = service::authenticate_token(&auth.db, &auth.policy, token).await?;
            if user.is_none() {
                return Err(ApiError::unauthorized("登录会话无效或已过期"));
            }
        }
    }
    #[cfg(not(feature = "auth"))]
    {
        if auth.auth_required {
            return Err(ApiError::unauthorized("缺少登录用户信息或会话已过期"));
        }
    }
    Ok(next.run(req).await)
}

#[cfg(feature = "auth")]
mod local_auth_routes {
    use super::*;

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
            .route("/permissions", get(handle_list_permissions))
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
) -> Result<impl IntoResponse, ApiError> {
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
    let mut resp_headers = HeaderMap::new();
    let cookie_val = format!(
        "{SESSION_COOKIE_NAME}={}; HttpOnly; SameSite=Lax; Path=/",
        resp.token
    );
    if let Ok(hv) = HeaderValue::from_str(&cookie_val) {
        resp_headers.insert(header::SET_COOKIE, hv);
    }
    Ok((resp_headers, crate::ApiResponse::ok(resp)))
}

async fn handle_logout<S: HasAuthState>(
    State(state): State<S>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let auth = state.auth_state();
    if let Some(token) = extract_bearer_token(&headers) {
        let _ = service::logout(&auth.db, token).await;
    }
    let mut resp_headers = HeaderMap::new();
    let clear_cookie = format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    if let Ok(hv) = HeaderValue::from_str(&clear_cookie) {
        resp_headers.insert(header::SET_COOKIE, hv);
    }
    (resp_headers, crate::ApiResponse::empty())
}

async fn handle_me(CurrentUser(user): CurrentUser) -> crate::ApiResponse<AuthUser> {
    crate::ApiResponse::ok(user)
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
) -> Result<crate::EmptyResponse, ApiError> {
    let auth = state.auth_state();
    service::change_password(
        &auth.db,
        &auth.policy,
        &user,
        &req.old_password,
        &req.new_password,
    )
    .await?;
    Ok(crate::ApiResponse::empty())
}

async fn handle_list_users<S: HasAuthState>(
    State(state): State<S>,
    user: CurrentUser,
) -> Result<crate::ApiResponse<Vec<flystem_auth::entity::user::Model>>, ApiError> {
    user.require_permission("sys:user:read")?;
    let auth = state.auth_state();
    let users = service::list_users(&auth.db).await?;
    Ok(crate::ApiResponse::ok(users))
}

async fn handle_create_user<S: HasAuthState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<CreateUserInput>,
) -> Result<crate::ApiResponse<flystem_auth::entity::user::Model>, ApiError> {
    user.require_permission("sys:user:create")?;
    let auth = state.auth_state();
    let created = service::create_user(&auth.db, &auth.policy, user.0.user.id, input).await?;
    Ok(crate::ApiResponse::created(created))
}

async fn handle_list_roles<S: HasAuthState>(
    State(state): State<S>,
    user: CurrentUser,
) -> Result<crate::ApiResponse<Vec<flystem_auth::entity::role::Model>>, ApiError> {
    user.require_permission("sys:role:read")?;
    let auth = state.auth_state();
    let roles = service::list_roles(&auth.db).await?;
    Ok(crate::ApiResponse::ok(roles))
}

    async fn handle_list_permissions(
        user: CurrentUser,
    ) -> Result<crate::ApiResponse<Vec<crate::registry::PermissionInfo>>, ApiError> {
        user.require_permission("sys:role:read")?;
        Ok(crate::ApiResponse::ok(crate::registry::registered_permissions()))
    }
}

#[cfg(feature = "auth")]
pub use local_auth_routes::router;

#[cfg(all(feature = "auth", feature = "openapi"))]
mod auth_openapi {
    use utoipa::OpenApi;

    #[derive(utoipa::ToSchema)]
    #[allow(dead_code)]
    struct AuthLoginBody {
        username: String,
        password: String,
    }

    #[derive(utoipa::ToSchema)]
    #[allow(dead_code)]
    struct AuthChangePasswordBody {
        old_password: String,
        new_password: String,
    }

    #[utoipa::path(
        post,
        path = "/login",
        tag = "auth",
        request_body = AuthLoginBody,
        responses(
            (status = 200, description = "登录成功，返回 Bearer Token 并写入 HttpOnly Session Cookie"),
            (status = 401, description = "用户名或密码错误")
        )
    )]
    #[allow(dead_code)]
    fn login_stub() {}

    #[utoipa::path(
        post,
        path = "/logout",
        tag = "auth",
        security(("bearer_auth" = [])),
        responses((status = 200, description = "退出登录并吊销当前会话"))
    )]
    #[allow(dead_code)]
    fn logout_stub() {}

    #[utoipa::path(
        get,
        path = "/me",
        tag = "auth",
        security(("bearer_auth" = [])),
        responses(
            (status = 200, description = "当前登录用户信息、角色与权限列表"),
            (status = 401, description = "未登录或会话过期")
        )
    )]
    #[allow(dead_code)]
    fn me_stub() {}

    #[utoipa::path(
        post,
        path = "/change-password",
        tag = "auth",
        security(("bearer_auth" = [])),
        request_body = AuthChangePasswordBody,
        responses(
            (status = 200, description = "密码修改成功"),
            (status = 400, description = "旧密码错误或新密码不符合复杂度策略")
        )
    )]
    #[allow(dead_code)]
    fn change_password_stub() {}

    #[utoipa::path(
        get,
        path = "/users",
        tag = "auth",
        description = "所需权限: `sys:user:read`",
        security(("bearer_auth" = [])),
        responses((status = 200, description = "用户列表"))
    )]
    #[allow(dead_code)]
    fn list_users_stub() {}

    #[utoipa::path(
        post,
        path = "/users",
        tag = "auth",
        description = "所需权限: `sys:user:create`",
        security(("bearer_auth" = [])),
        responses((status = 201, description = "创建用户"))
    )]
    #[allow(dead_code)]
    fn create_user_stub() {}

    #[utoipa::path(
        get,
        path = "/roles",
        tag = "auth",
        description = "所需权限: `sys:role:read`",
        security(("bearer_auth" = [])),
        responses((status = 200, description = "角色列表"))
    )]
    #[allow(dead_code)]
    fn list_roles_stub() {}

    #[utoipa::path(
        get,
        path = "/permissions",
        tag = "auth",
        description = "所需权限: `sys:role:read`",
        security(("bearer_auth" = [])),
        responses((status = 200, description = "全站已注册权限码目录（供角色授权与菜单配置下拉选择）", body = [crate::registry::PermissionInfo]))
    )]
    #[allow(dead_code)]
    fn list_permissions_stub() {}

    #[derive(OpenApi)]
    #[openapi(
        tags((name = "auth", description = "认证与 RBAC 用户/角色/权限管理")),
        paths(
            login_stub,
            logout_stub,
            me_stub,
            change_password_stub,
            list_users_stub,
            create_user_stub,
            list_roles_stub,
            list_permissions_stub
        ),
        components(schemas(AuthLoginBody, AuthChangePasswordBody, crate::registry::PermissionInfo))
    )]
    pub(super) struct AuthApiDoc;
}

/// 返回内置认证与 RBAC 路由的 OpenAPI 片段（相对路径 `/login`、`/logout`、`/me`、`/change-password`、`/users`、`/roles`、`/permissions`）。
#[cfg(all(feature = "auth", feature = "openapi"))]
pub fn openapi() -> utoipa::openapi::OpenApi {
    <auth_openapi::AuthApiDoc as utoipa::OpenApi>::openapi()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "auth")]
    #[test]
    fn bearer_header_takes_precedence_over_session_cookie() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("other=1; flystem_session=cookie_tok_123; theme=dark"),
        );
        assert_eq!(extract_bearer_token(&headers), Some("cookie_tok_123"));

        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer header_tok_456"),
        );
        assert_eq!(extract_bearer_token(&headers), Some("header_tok_456"));
    }

    #[crate::require_permission("trade:order:approve", desc = "审批订单")]
    async fn demo_approve_order() -> Result<&'static str, ApiError> {
        Ok("approved")
    }

    // 2 段式简写：无 flystem-codegen 时自动补齐当前 crate 模块名（flystem-axum）
    #[crate::require_permission("order:cancel", desc = "取消订单")]
    async fn demo_cancel_order() -> Result<&'static str, ApiError> {
        Ok("cancelled")
    }

    #[crate::require_permission(any("trade:order:approve", "trade:order:admin"))]
    async fn demo_any_order() -> Result<&'static str, ApiError> {
        Ok("any-ok")
    }

    #[crate::require_permission(all("trade:order:read", "finance:audit:read"))]
    async fn demo_all_order() -> Result<&'static str, ApiError> {
        Ok("all-ok")
    }

    crate::register_permissions! {
        "dashboard:overview:view" => ("dashboard", "查看总览看板"),
    }

    #[tokio::test]
    async fn require_permission_macro_and_forwarded_principal_work_end_to_end() {
        use axum::http::{Request, StatusCode};
        use axum::response::IntoResponse as _;

        // 1. 验证权限目录自动收集（宏注册 + 2 段自动补齐模块名 + 手动注册 + 内置模块）与智能去重
        assert_eq!(crate::flystem_module_name!(), "flystem-axum");
        let perms = crate::registry::registered_permissions();
        let approve = perms.iter().find(|p| p.code == "trade:order:approve").unwrap();
        assert_eq!(approve.group, "trade");
        assert_eq!(approve.description, "审批订单");
        let cancel = perms.iter().find(|p| p.code == "flystem-axum:order:cancel").unwrap();
        assert_eq!(cancel.group, "flystem-axum");
        assert_eq!(cancel.description, "取消订单");
        assert!(perms
            .iter()
            .any(|p| p.code == "dashboard:overview:view" && p.description == "查看总览看板"));
        #[cfg(feature = "auth")]
        {
            assert!(perms.iter().any(|p| p.code == "sys:user:read"));
            assert!(perms.iter().any(|p| p.code == "sys:role:read"));
        }

        // 2. 验证 ForwardedPrincipal（模式 2 Java FFI 透传）无需 DB 会话与 flystem-auth 即可精确 401 / 403 / 200
        #[cfg(feature = "auth")]
        let state = AuthState::new(
            DatabaseConnection::default(),
            AuthSecurityPolicy::default(),
            true,
        );
        #[cfg(not(feature = "auth"))]
        let state = AuthState::new(DatabaseConnection::default(), true);

        let extract = |fp: ForwardedPrincipal| {
            let st = state.clone();
            async move {
                let mut req = Request::builder().uri("/test").body(()).unwrap();
                req.extensions_mut().insert(fp);
                let (mut parts, _) = req.into_parts();
                CrudAuth::from_request_parts(&mut parts, &st).await.unwrap()
            }
        };

        // 未认证 -> 401
        let auth = extract(ForwardedPrincipal {
            auth_required: true,
            ..Default::default()
        })
        .await;
        let err = demo_approve_order(auth).await.unwrap_err();
        assert_eq!(err.into_response().status(), StatusCode::UNAUTHORIZED);

        // 已认证但缺少权限 -> 403
        let auth = extract(ForwardedPrincipal {
            auth_required: true,
            username: Some("alice".into()),
            permissions: vec!["trade:order:read".into()],
            ..Default::default()
        })
        .await;
        let err = demo_approve_order(auth).await.unwrap_err();
        assert_eq!(err.into_response().status(), StatusCode::FORBIDDEN);

        // 通配符 trade:* -> 200
        let auth = extract(ForwardedPrincipal {
            auth_required: true,
            username: Some("bob".into()),
            permissions: vec!["trade:*".into()],
            ..Default::default()
        })
        .await;
        assert_eq!(demo_approve_order(auth).await.unwrap(), "approved");

        // any(...) 命中第二个权限 -> 200
        let auth = extract(ForwardedPrincipal {
            auth_required: true,
            username: Some("carol".into()),
            permissions: vec!["trade:order:admin".into()],
            ..Default::default()
        })
        .await;
        assert_eq!(demo_any_order(auth).await.unwrap(), "any-ok");

        // all(...) 缺一个权限 -> 403；补齐（含中间段通配 *:*:read）-> 200
        let auth = extract(ForwardedPrincipal {
            auth_required: true,
            username: Some("dave".into()),
            permissions: vec!["trade:order:read".into()],
            ..Default::default()
        })
        .await;
        let err = demo_all_order(auth).await.unwrap_err();
        assert_eq!(err.into_response().status(), StatusCode::FORBIDDEN);

        let auth = extract(ForwardedPrincipal {
            auth_required: true,
            username: Some("dave".into()),
            permissions: vec!["*:*:read".into()],
            ..Default::default()
        })
        .await;
        assert_eq!(demo_all_order(auth).await.unwrap(), "all-ok");
    }
}
