//! Axum 后台系统通用路由（字典 / 动态配置 / 审计日志 / 树形菜单 / 站内公告）与自动写操作审计中间件。

use std::time::Instant;

use axum::extract::{Path, Query, Request, State};
use axum::http::Method;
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

crate::register_permissions! {
    "sys:dict:read"     => ("sys", "查看数据字典"),
    "sys:dict:write"    => ("sys", "管理数据字典"),
    "sys:setting:read"  => ("sys", "查看系统配置"),
    "sys:setting:write" => ("sys", "修改系统配置"),
    "sys:audit:read"    => ("sys", "查看操作审计日志"),
    "sys:menu:read"     => ("sys", "查看系统菜单"),
    "sys:menu:write"    => ("sys", "管理系统菜单"),
    "sys:notice:read"   => ("sys", "查看站内公告"),
    "sys:notice:write"  => ("sys", "管理站内公告"),
}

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
        .route("/dict/items", post(handle_create_dict_item::<S>))
        .route(
            "/dict/items/{id}",
            get(handle_list_dict_items::<S>)
                .put(handle_update_dict_item::<S>)
                .delete(handle_delete_dict_item::<S>),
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
) -> Result<crate::ApiResponse<Vec<flystem_system::entity::dict_type::Model>>, ApiError> {
    user.require_permission("sys:dict:read")?;
    Ok(crate::ApiResponse::ok(
        dict::list_types(&state.system_state().db).await?,
    ))
}

async fn handle_create_dict_type<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<dict::CreateDictTypeInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::dict_type::Model>, ApiError> {
    user.require_permission("sys:dict:write")?;
    let created = dict::create_type(&state.system_state().db, input, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::created(created))
}

async fn handle_update_dict_type<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<dict::UpdateDictTypeInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::dict_type::Model>, ApiError> {
    user.require_permission("sys:dict:write")?;
    let updated =
        dict::update_type(&state.system_state().db, id, input, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::ok(updated))
}

async fn handle_delete_dict_type<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<crate::EmptyResponse, ApiError> {
    user.require_permission("sys:dict:write")?;
    dict::soft_delete_type(&state.system_state().db, id, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::empty())
}

#[derive(Deserialize, Default)]
struct DictItemsQuery {
    include_disabled: Option<bool>,
}

async fn handle_list_dict_items<S: HasSystemState>(
    State(state): State<S>,
    Path(type_code): Path<String>,
    Query(q): Query<DictItemsQuery>,
) -> Result<crate::ApiResponse<Vec<flystem_system::entity::dict_item::Model>>, ApiError> {
    let only_enabled = q.include_disabled != Some(true);
    Ok(crate::ApiResponse::ok(
        dict::list_items_by_type(&state.system_state().db, &type_code, only_enabled).await?,
    ))
}

async fn handle_create_dict_item<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<dict::CreateDictItemInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::dict_item::Model>, ApiError> {
    user.require_permission("sys:dict:write")?;
    let created = dict::create_item(&state.system_state().db, input, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::created(created))
}

async fn handle_update_dict_item<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<dict::UpdateDictItemInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::dict_item::Model>, ApiError> {
    user.require_permission("sys:dict:write")?;
    let updated =
        dict::update_item(&state.system_state().db, id, input, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::ok(updated))
}

async fn handle_delete_dict_item<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<crate::EmptyResponse, ApiError> {
    user.require_permission("sys:dict:write")?;
    dict::soft_delete_item(&state.system_state().db, id, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::empty())
}

// ---- Setting handlers ----

async fn handle_public_settings<S: HasSystemState>(
    State(state): State<S>,
) -> Result<crate::ApiResponse<std::collections::BTreeMap<String, String>>, ApiError> {
    Ok(crate::ApiResponse::ok(
        setting::get_public_map(&state.system_state().db).await?,
    ))
}

#[derive(Deserialize, Default)]
struct SettingListQuery {
    group_key: Option<String>,
}

async fn handle_list_settings<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(q): Query<SettingListQuery>,
) -> Result<crate::ApiResponse<Vec<flystem_system::entity::setting::Model>>, ApiError> {
    user.require_permission("sys:setting:read")?;
    Ok(crate::ApiResponse::ok(
        setting::list_masked(&state.system_state().db, q.group_key.as_deref()).await?,
    ))
}

async fn handle_upsert_setting<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(key): Path<String>,
    Json(input): Json<setting::UpsertSettingInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::setting::Model>, ApiError> {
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
    Ok(crate::ApiResponse::ok(saved))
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
) -> Result<crate::ApiResponse<PagedList<flystem_system::entity::audit_log::Model>>, ApiError> {
    user.require_permission("sys:audit:read")?;
    let res = audit::list_logs(
        &state.system_state().db,
        params.filter,
        PageSpec::new(params.page.page, params.page.page_size),
    )
    .await?;
    Ok(crate::ApiResponse::ok(res))
}

// ---- Menu handlers ----

async fn handle_my_menus<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
) -> Result<crate::ApiResponse<Vec<menu::MenuTreeNode>>, ApiError> {
    Ok(crate::ApiResponse::ok(
        menu::list_user_menu_tree(&state.system_state().db, &user.0.permissions).await?,
    ))
}

async fn handle_list_menus<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
) -> Result<crate::ApiResponse<Vec<flystem_system::entity::menu::Model>>, ApiError> {
    user.require_permission("sys:menu:read")?;
    Ok(crate::ApiResponse::ok(
        menu::list_all(&state.system_state().db).await?,
    ))
}

async fn handle_create_menu<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<menu::CreateMenuInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::menu::Model>, ApiError> {
    user.require_permission("sys:menu:write")?;
    let created = menu::create_menu(&state.system_state().db, input, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::created(created))
}

async fn handle_update_menu<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<menu::UpdateMenuInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::menu::Model>, ApiError> {
    user.require_permission("sys:menu:write")?;
    let updated =
        menu::update_menu(&state.system_state().db, id, input, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::ok(updated))
}

async fn handle_delete_menu<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<crate::EmptyResponse, ApiError> {
    user.require_permission("sys:menu:write")?;
    menu::soft_delete_menu(&state.system_state().db, id, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::empty())
}

// ---- Notice handlers ----

async fn handle_my_notices<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(page): Query<PageQuery>,
) -> Result<crate::ApiResponse<PagedList<notice::UserNoticeItem>>, ApiError> {
    let res = notice::list_for_user(
        &state.system_state().db,
        user.0.user.id,
        PageSpec::new(page.page, page.page_size),
    )
    .await?;
    Ok(crate::ApiResponse::ok(res))
}

async fn handle_mark_notice_read<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<crate::EmptyResponse, ApiError> {
    notice::mark_read(&state.system_state().db, id, user.0.user.id).await?;
    Ok(crate::ApiResponse::empty())
}

async fn handle_list_notices<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(page): Query<PageQuery>,
) -> Result<crate::ApiResponse<PagedList<flystem_system::entity::notice::Model>>, ApiError> {
    user.require_permission("sys:notice:read")?;
    let res = notice::list_admin(
        &state.system_state().db,
        PageSpec::new(page.page, page.page_size),
    )
    .await?;
    Ok(crate::ApiResponse::ok(res))
}

async fn handle_create_notice<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Json(input): Json<notice::CreateNoticeInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::notice::Model>, ApiError> {
    user.require_permission("sys:notice:write")?;
    let created =
        notice::create_notice(&state.system_state().db, input, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::created(created))
}

async fn handle_update_notice<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(input): Json<notice::UpdateNoticeInput>,
) -> Result<crate::ApiResponse<flystem_system::entity::notice::Model>, ApiError> {
    user.require_permission("sys:notice:write")?;
    let updated =
        notice::update_notice(&state.system_state().db, id, input, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::ok(updated))
}

async fn handle_delete_notice<S: HasSystemState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<crate::EmptyResponse, ApiError> {
    user.require_permission("sys:notice:write")?;
    notice::soft_delete_notice(&state.system_state().db, id, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::empty())
}

#[cfg(feature = "openapi")]
mod system_openapi {
    use utoipa::OpenApi;

    #[utoipa::path(get, path = "/dict/types", tag = "system-dict", description = "所需权限: `sys:dict:read`", security(("bearer_auth" = [])), responses((status = 200, description = "字典类型列表")))]
    #[allow(dead_code)]
    fn list_dict_types_stub() {}
    #[utoipa::path(post, path = "/dict/types", tag = "system-dict", description = "所需权限: `sys:dict:write`", security(("bearer_auth" = [])), responses((status = 201, description = "创建字典类型")))]
    #[allow(dead_code)]
    fn create_dict_type_stub() {}
    #[utoipa::path(put, path = "/dict/types/{id}", tag = "system-dict", description = "所需权限: `sys:dict:write`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "字典类型 ID")), responses((status = 200, description = "更新字典类型")))]
    #[allow(dead_code)]
    fn update_dict_type_stub() {}
    #[utoipa::path(delete, path = "/dict/types/{id}", tag = "system-dict", description = "所需权限: `sys:dict:write`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "字典类型 ID")), responses((status = 200, description = "删除字典类型")))]
    #[allow(dead_code)]
    fn delete_dict_type_stub() {}
    #[utoipa::path(post, path = "/dict/items", tag = "system-dict", description = "所需权限: `sys:dict:write`", security(("bearer_auth" = [])), responses((status = 201, description = "创建字典项")))]
    #[allow(dead_code)]
    fn create_dict_item_stub() {}
    #[utoipa::path(get, path = "/dict/items/{id}", tag = "system-dict", security(("bearer_auth" = [])), params(("id" = String, Path, description = "字典类型 ID")), responses((status = 200, description = "按字典类型查询字典项")))]
    #[allow(dead_code)]
    fn list_dict_items_stub() {}
    #[utoipa::path(put, path = "/dict/items/{id}", tag = "system-dict", description = "所需权限: `sys:dict:write`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "字典项 ID")), responses((status = 200, description = "更新字典项")))]
    #[allow(dead_code)]
    fn update_dict_item_stub() {}
    #[utoipa::path(delete, path = "/dict/items/{id}", tag = "system-dict", description = "所需权限: `sys:dict:write`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "字典项 ID")), responses((status = 200, description = "删除字典项")))]
    #[allow(dead_code)]
    fn delete_dict_item_stub() {}

    #[utoipa::path(get, path = "/settings/public", tag = "system-setting", responses((status = 200, description = "公开系统配置（无需登录）")))]
    #[allow(dead_code)]
    fn public_settings_stub() {}
    #[utoipa::path(get, path = "/settings", tag = "system-setting", description = "所需权限: `sys:setting:read`", security(("bearer_auth" = [])), responses((status = 200, description = "全部系统配置列表")))]
    #[allow(dead_code)]
    fn list_settings_stub() {}
    #[utoipa::path(put, path = "/settings/{key}", tag = "system-setting", description = "所需权限: `sys:setting:write`", security(("bearer_auth" = [])), params(("key" = String, Path, description = "配置键名")), responses((status = 200, description = "新增或更新系统配置")))]
    #[allow(dead_code)]
    fn upsert_setting_stub() {}

    #[utoipa::path(get, path = "/audit-logs", tag = "system-audit", description = "所需权限: `sys:audit:read`", security(("bearer_auth" = [])), responses((status = 200, description = "分页查询操作审计日志")))]
    #[allow(dead_code)]
    fn list_audit_logs_stub() {}

    #[utoipa::path(get, path = "/menus/my", tag = "system-menu", security(("bearer_auth" = [])), responses((status = 200, description = "当前用户可见菜单树")))]
    #[allow(dead_code)]
    fn my_menus_stub() {}
    #[utoipa::path(get, path = "/menus", tag = "system-menu", description = "所需权限: `sys:menu:read`", security(("bearer_auth" = [])), responses((status = 200, description = "全部菜单列表")))]
    #[allow(dead_code)]
    fn list_menus_stub() {}
    #[utoipa::path(post, path = "/menus", tag = "system-menu", description = "所需权限: `sys:menu:write`", security(("bearer_auth" = [])), responses((status = 201, description = "创建菜单")))]
    #[allow(dead_code)]
    fn create_menu_stub() {}
    #[utoipa::path(put, path = "/menus/{id}", tag = "system-menu", description = "所需权限: `sys:menu:write`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "菜单 ID")), responses((status = 200, description = "更新菜单")))]
    #[allow(dead_code)]
    fn update_menu_stub() {}
    #[utoipa::path(delete, path = "/menus/{id}", tag = "system-menu", description = "所需权限: `sys:menu:write`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "菜单 ID")), responses((status = 200, description = "删除菜单")))]
    #[allow(dead_code)]
    fn delete_menu_stub() {}

    #[utoipa::path(get, path = "/notices/my", tag = "system-notice", security(("bearer_auth" = [])), responses((status = 200, description = "当前用户可见公告通知")))]
    #[allow(dead_code)]
    fn my_notices_stub() {}
    #[utoipa::path(post, path = "/notices/{id}/read", tag = "system-notice", security(("bearer_auth" = [])), params(("id" = String, Path, description = "通知 ID")), responses((status = 200, description = "标记通知已读")))]
    #[allow(dead_code)]
    fn mark_notice_read_stub() {}
    #[utoipa::path(get, path = "/notices", tag = "system-notice", description = "所需权限: `sys:notice:read`", security(("bearer_auth" = [])), responses((status = 200, description = "全部通知列表")))]
    #[allow(dead_code)]
    fn list_notices_stub() {}
    #[utoipa::path(post, path = "/notices", tag = "system-notice", description = "所需权限: `sys:notice:write`", security(("bearer_auth" = [])), responses((status = 201, description = "创建通知")))]
    #[allow(dead_code)]
    fn create_notice_stub() {}
    #[utoipa::path(put, path = "/notices/{id}", tag = "system-notice", description = "所需权限: `sys:notice:write`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "通知 ID")), responses((status = 200, description = "更新通知")))]
    #[allow(dead_code)]
    fn update_notice_stub() {}
    #[utoipa::path(delete, path = "/notices/{id}", tag = "system-notice", description = "所需权限: `sys:notice:write`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "通知 ID")), responses((status = 200, description = "删除通知")))]
    #[allow(dead_code)]
    fn delete_notice_stub() {}

    #[derive(OpenApi)]
    #[openapi(
        tags(
            (name = "system-dict", description = "系统管理 - 数据字典"),
            (name = "system-setting", description = "系统管理 - 系统配置"),
            (name = "system-audit", description = "系统管理 - 审计日志"),
            (name = "system-menu", description = "系统管理 - 菜单导航"),
            (name = "system-notice", description = "系统管理 - 公告通知"),
        ),
        paths(
            list_dict_types_stub, create_dict_type_stub, update_dict_type_stub, delete_dict_type_stub,
            create_dict_item_stub, list_dict_items_stub, update_dict_item_stub, delete_dict_item_stub,
            public_settings_stub, list_settings_stub, upsert_setting_stub,
            list_audit_logs_stub,
            my_menus_stub, list_menus_stub, create_menu_stub, update_menu_stub, delete_menu_stub,
            my_notices_stub, mark_notice_read_stub, list_notices_stub, create_notice_stub, update_notice_stub, delete_notice_stub,
        )
    )]
    pub(super) struct SystemApiDoc;
}

/// 返回后台系统管理路由的 OpenAPI 文档（`mount_prefix` 为实际挂载前缀，如 `"/api/sys"`）。
#[cfg(feature = "openapi")]
pub fn openapi(mount_prefix: &str) -> utoipa::openapi::OpenApi {
    crate::openapi::prefix_paths(<system_openapi::SystemApiDoc as utoipa::OpenApi>::openapi(), mount_prefix)
}
