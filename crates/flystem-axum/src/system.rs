//! Axum 后台系统通用路由（字典 / 动态配置 / 审计日志 / 树形菜单 / 站内公告）与自动写操作审计中间件。

use std::time::Instant;

use axum::extract::{Path, Query, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use flystem_seaorm_core::crud::{PageSpec, PagedList};
use flystem_system::service::{audit, dict, menu, notice, setting};
use flystem_system::SystemConfig;
use sea_orm::DatabaseConnection;
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::{extract_bearer_token, CurrentUser, HasAuthState};
use crate::error::ApiError;
use crate::pagination::PageQuery;

/// `flystem-system` 运行时状态，供业务 `AppState` 组合并通过 [`HasSystemState`] 暴露。
#[derive(Clone)]
pub struct SystemState {
    pub db: DatabaseConnection,
    pub config: SystemConfig,
}

impl SystemState {
    pub fn new(db: DatabaseConnection, config: SystemConfig) -> Self {
        Self { db, config }
    }
}

/// 业务 `AppState` 实现此 trait 后即可挂载 [`router`] 与 [`audit_middleware`]。
pub trait HasSystemState: HasAuthState {
    fn system_state(&self) -> SystemState;
}

/// 开箱即用的后台系统路由，建议在业务侧 `.nest("/api/sys", flystem_axum::system::router())`。
pub fn router<S>() -> Router<S>
where
    S: HasSystemState + Clone + Send + Sync + 'static,
{
    Router::new()
        // Dict
        .route(
            "/dict/types",
            get(handle_list_dict_types::<S>).post(handle_create_dict_type::<S>),
        )
        .route(
            "/dict/types/{id}",
            put(handle_update_dict_type::<S>).delete(handle_delete_dict_type::<S>),
        )
        .route("/dict/items/{type_code}", get(handle_list_dict_items::<S>))
        .route("/dict/items", post(handle_create_dict_item::<S>))
        .route(
            "/dict/items/{id}",
            put(handle_update_dict_item::<S>).delete(handle_delete_dict_item::<S>),
        )
        // Setting
        .route("/settings/public", get(handle_public_settings::<S>))
        .route("/settings", get(handle_list_settings::<S>))
        .route("/settings/{key}", put(handle_upsert_setting::<S>))
        // Audit
        .route("/audit-logs", get(handle_list_audit_logs::<S>))
        // Menu
        .route("/menus/my", get(handle_my_menus::<S>))
        .route(
            "/menus",
            get(handle_list_menus::<S>).post(handle_create_menu::<S>),
        )
        .route(
            "/menus/{id}",
            put(handle_update_menu::<S>).delete(handle_delete_menu::<S>),
        )
        // Notice
        .route("/notices/my", get(handle_my_notices::<S>))
        .route("/notices/{id}/read", post(handle_mark_notice_read::<S>))
        .route(
            "/notices",
            get(handle_list_notices::<S>).post(handle_create_notice::<S>),
        )
        .route(
            "/notices/{id}",
            put(handle_update_notice::<S>).delete(handle_delete_notice::<S>),
        )
}

/// 可选 Axum 审计中间件：自动记录所有非 GET/HEAD/OPTIONS 写操作到 `sys_audit_logs`（按 `SystemConfig.audit_enabled` 控制）。
pub async fn audit_middleware<S: HasSystemState>(
    State(state): State<S>,
    req: Request,
    next: Next,
) -> Response {
    let sys = state.system_state();
    let method = req.method().clone();
    let path = req.uri().path().to_string();

    if !sys.config.audit_enabled
        || matches!(method, Method::GET | Method::HEAD | Method::OPTIONS)
        || path.starts_with("/api/auth/login")
    {
        return next.run(req).await;
    }

    let ip = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string());
    let ua = req
        .headers()
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let (actor_id, actor_name) = if let Some(token) = extract_bearer_token(req.headers()) {
        let auth = state.auth_state();
        match flystem_auth::service::authenticate_token(&auth.db, &auth.policy, token).await {
            Ok(Some(u)) => (Some(u.user.id), Some(u.user.username)),
            _ => (None, None),
        }
    } else {
        (None, None)
    };

    let started = Instant::now();
    let resp = next.run(req).await;
    let duration_ms = started.elapsed().as_millis() as i64;
    let status_code = resp.status().as_u16() as i32;

    let resource = path
        .trim_start_matches("/api/")
        .split('/')
        .next()
        .unwrap_or("unknown")
        .to_string();

    let _ = audit::record(
        &sys.db,
        audit::AuditRecordInput {
            actor_id,
            actor_name,
            action: method.as_str().to_string(),
            resource,
            resource_id: None,
            method: method.as_str().to_string(),
            path,
            status_code,
            duration_ms,
            ip,
            ua,
            detail: None,
        },
    )
    .await;

    resp
}

// ---- Dict handlers ----

async fn handle_list_dict_types<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
) -> Result<Json<Vec<flystem_system::entity::dict_type::Model>>, ApiError> {
    user.require_permission("sys:dict:read")?;
    Ok(Json(dict::list_types(&state.system_state().db).await?))
}

async fn handle_create_dict_type<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<dict::CreateDictTypeInput>,
) -> Result<(StatusCode, Json<flystem_system::entity::dict_type::Model>), ApiError> {
    user.require_permission("sys:dict:write")?;
    let created = dict::create_type(&state.system_state().db, input, Some(user.0.user.id)).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn handle_update_dict_type<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<dict::UpdateDictTypeInput>,
) -> Result<Json<flystem_system::entity::dict_type::Model>, ApiError> {
    user.require_permission("sys:dict:write")?;
    let updated =
        dict::update_type(&state.system_state().db, id, input, Some(user.0.user.id)).await?;
    Ok(Json(updated))
}

async fn handle_delete_dict_type<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    user.require_permission("sys:dict:write")?;
    dict::soft_delete_type(&state.system_state().db, id, Some(user.0.user.id)).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize, Default)]
struct DictItemsQuery {
    include_disabled: Option<bool>,
}

async fn handle_list_dict_items<S: HasSystemState>(
    State(state): State<S>,
    Path(type_code): Path<String>,
    Query(q): Query<DictItemsQuery>,
) -> Result<Json<Vec<flystem_system::entity::dict_item::Model>>, ApiError> {
    let only_enabled = q.include_disabled != Some(true);
    Ok(Json(
        dict::list_items_by_type(&state.system_state().db, &type_code, only_enabled).await?,
    ))
}

async fn handle_create_dict_item<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<dict::CreateDictItemInput>,
) -> Result<(StatusCode, Json<flystem_system::entity::dict_item::Model>), ApiError> {
    user.require_permission("sys:dict:write")?;
    let created = dict::create_item(&state.system_state().db, input, Some(user.0.user.id)).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn handle_update_dict_item<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<dict::UpdateDictItemInput>,
) -> Result<Json<flystem_system::entity::dict_item::Model>, ApiError> {
    user.require_permission("sys:dict:write")?;
    let updated =
        dict::update_item(&state.system_state().db, id, input, Some(user.0.user.id)).await?;
    Ok(Json(updated))
}

async fn handle_delete_dict_item<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    user.require_permission("sys:dict:write")?;
    dict::soft_delete_item(&state.system_state().db, id, Some(user.0.user.id)).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ---- Setting handlers ----

async fn handle_public_settings<S: HasSystemState>(
    State(state): State<S>,
) -> Result<Json<std::collections::BTreeMap<String, String>>, ApiError> {
    Ok(Json(setting::get_public_map(&state.system_state().db).await?))
}

#[derive(Deserialize, Default)]
struct SettingListQuery {
    group_key: Option<String>,
}

async fn handle_list_settings<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(q): Query<SettingListQuery>,
) -> Result<Json<Vec<flystem_system::entity::setting::Model>>, ApiError> {
    user.require_permission("sys:setting:read")?;
    Ok(Json(
        setting::list_masked(&state.system_state().db, q.group_key.as_deref()).await?,
    ))
}

async fn handle_upsert_setting<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(key): Path<String>,
    Json(input): Json<setting::UpsertSettingInput>,
) -> Result<Json<flystem_system::entity::setting::Model>, ApiError> {
    user.require_permission("sys:setting:write")?;
    let sys = state.system_state();
    let saved = setting::upsert(
        &sys.db,
        &key,
        input,
        sys.config.setting_crypto_key.as_deref(),
        Some(user.0.user.id),
    )
    .await?;
    Ok(Json(saved))
}

// ---- Audit handlers ----

#[derive(Deserialize)]
struct AuditListParams {
    #[serde(flatten)]
    page: PageQuery,
    #[serde(flatten)]
    filter: audit::AuditQuery,
}

async fn handle_list_audit_logs<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(params): Query<AuditListParams>,
) -> Result<Json<PagedList<flystem_system::entity::audit_log::Model>>, ApiError> {
    user.require_permission("sys:audit:read")?;
    let res = audit::list_logs(
        &state.system_state().db,
        params.filter,
        PageSpec::new(params.page.page, params.page.page_size),
    )
    .await?;
    Ok(Json(res))
}

// ---- Menu handlers ----

async fn handle_my_menus<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
) -> Result<Json<Vec<menu::MenuTreeNode>>, ApiError> {
    Ok(Json(
        menu::list_user_menu_tree(&state.system_state().db, &user.0.permissions).await?,
    ))
}

async fn handle_list_menus<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
) -> Result<Json<Vec<flystem_system::entity::menu::Model>>, ApiError> {
    user.require_permission("sys:menu:read")?;
    Ok(Json(menu::list_all(&state.system_state().db).await?))
}

async fn handle_create_menu<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<menu::CreateMenuInput>,
) -> Result<(StatusCode, Json<flystem_system::entity::menu::Model>), ApiError> {
    user.require_permission("sys:menu:write")?;
    let created = menu::create_menu(&state.system_state().db, input, Some(user.0.user.id)).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn handle_update_menu<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<menu::UpdateMenuInput>,
) -> Result<Json<flystem_system::entity::menu::Model>, ApiError> {
    user.require_permission("sys:menu:write")?;
    let updated =
        menu::update_menu(&state.system_state().db, id, input, Some(user.0.user.id)).await?;
    Ok(Json(updated))
}

async fn handle_delete_menu<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    user.require_permission("sys:menu:write")?;
    menu::soft_delete_menu(&state.system_state().db, id, Some(user.0.user.id)).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ---- Notice handlers ----

async fn handle_my_notices<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(page): Query<PageQuery>,
) -> Result<Json<PagedList<notice::UserNoticeItem>>, ApiError> {
    let res = notice::list_for_user(
        &state.system_state().db,
        user.0.user.id,
        PageSpec::new(page.page, page.page_size),
    )
    .await?;
    Ok(Json(res))
}

async fn handle_mark_notice_read<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    notice::mark_read(&state.system_state().db, id, user.0.user.id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn handle_list_notices<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(page): Query<PageQuery>,
) -> Result<Json<PagedList<flystem_system::entity::notice::Model>>, ApiError> {
    user.require_permission("sys:notice:read")?;
    let res = notice::list_admin(
        &state.system_state().db,
        PageSpec::new(page.page, page.page_size),
    )
    .await?;
    Ok(Json(res))
}

async fn handle_create_notice<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<notice::CreateNoticeInput>,
) -> Result<(StatusCode, Json<flystem_system::entity::notice::Model>), ApiError> {
    user.require_permission("sys:notice:write")?;
    let created =
        notice::create_notice(&state.system_state().db, input, Some(user.0.user.id)).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn handle_update_notice<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<notice::UpdateNoticeInput>,
) -> Result<Json<flystem_system::entity::notice::Model>, ApiError> {
    user.require_permission("sys:notice:write")?;
    let updated =
        notice::update_notice(&state.system_state().db, id, input, Some(user.0.user.id)).await?;
    Ok(Json(updated))
}

async fn handle_delete_notice<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    user.require_permission("sys:notice:write")?;
    notice::soft_delete_notice(&state.system_state().db, id, Some(user.0.user.id)).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
