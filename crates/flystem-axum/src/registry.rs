//! 基于 `inventory` 的链接期 CRUD Handler / Meta / OpenAPI 自注册中心。
//!
//! 每个由 `flystem-codegen` 生成的 `<entity>/handler.rs`（以及手写业务 handler）只需调用
//! `flystem_axum::registry::inventory::submit! { CrudRegistration { ... } }`，
//! 应用启动时通过 [`auto_router`] / [`auto_meta_all`] / [`auto_swagger_router`] 自动汇聚，
//! 无需在 `main.rs` 中逐一手动注册路由或合并 OpenAPI 文档。

use axum::Router;
use axum::routing::get;
use flystem_seaorm_core::query::QueryMeta;
use sea_orm::{DatabaseConnection, DbErr, schema::SchemaBuilder};

use crate::ApiResponse;
use crate::auth::{AuthState, CrudAuth};

pub use inventory;

/// 单个实体的自注册描述符。
pub struct CrudRegistration {
    /// 领域唯一标识（如 `"book"`）
    pub domain: &'static str,
    /// 相对挂载路径（如 `"/book"`）
    pub route: &'static str,
    /// 读权限码（如 `Some("couplet:book:read")`），用于聚合 `_meta` 过滤
    pub read_perm: Option<&'static str>,
    /// 返回以 [`AuthState`] 为状态的实体子路由
    pub router_fn: fn() -> Router<AuthState>,
    /// 返回该实体的 [`QueryMeta`]
    pub meta_fn: fn() -> QueryMeta,
    /// 可选：将该实体的 SeaORM `Entity` 注册到 `SchemaBuilder`，启动时自动建表
    pub schema_fn: Option<fn(SchemaBuilder) -> SchemaBuilder>,
    /// 可选：返回该实体的 `utoipa::openapi::OpenApi` 片段
    #[cfg(feature = "openapi")]
    pub openapi_fn: Option<fn() -> utoipa::openapi::OpenApi>,
}

impl CrudRegistration {
    pub const fn new(
        domain: &'static str,
        route: &'static str,
        read_perm: Option<&'static str>,
        router_fn: fn() -> Router<AuthState>,
        meta_fn: fn() -> QueryMeta,
    ) -> Self {
        Self {
            domain,
            route,
            read_perm,
            router_fn,
            meta_fn,
            schema_fn: None,
            #[cfg(feature = "openapi")]
            openapi_fn: None,
        }
    }

    pub const fn with_schema(mut self, schema_fn: fn(SchemaBuilder) -> SchemaBuilder) -> Self {
        self.schema_fn = Some(schema_fn);
        self
    }

    #[cfg(feature = "openapi")]
    pub const fn with_openapi(mut self, openapi_fn: fn() -> utoipa::openapi::OpenApi) -> Self {
        self.openapi_fn = Some(openapi_fn);
        self
    }
}

inventory::collect!(CrudRegistration);

/// 供非 CRUD 的自定义 Axum 模块通过 `inventory::submit!` 自注册 OpenAPI 片段。
#[cfg(feature = "openapi")]
pub struct OpenApiRegistration {
    pub openapi_fn: fn() -> utoipa::openapi::OpenApi,
}

#[cfg(feature = "openapi")]
inventory::collect!(OpenApiRegistration);

/// 单个接口/菜单权限码目录条目（由 `GET /api/auth/permissions` 返回，供角色授权与菜单配置下拉选择）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PermissionInfo {
    pub code: String,
    pub group: String,
    pub description: String,
}

/// 链接期权限目录自注册描述符（由 `#[require_permission]`、`#[flystem_crud]`、`register_permissions!` 或手动 `inventory::submit!` 提交）。
pub struct PermissionRegistration {
    pub code: &'static str,
    pub group: &'static str,
    pub description: &'static str,
}

impl PermissionRegistration {
    pub const fn new(code: &'static str, group: &'static str, description: &'static str) -> Self {
        Self {
            code,
            group,
            description,
        }
    }
}

inventory::collect!(PermissionRegistration);

/// 收集全站所有已注册权限码（按 `code` 去重并字典序排序；同一 `code` 多次注册时优先保留非空 `description` 与 `group`）。
pub fn registered_permissions() -> Vec<PermissionInfo> {
    let mut map: std::collections::BTreeMap<String, PermissionInfo> =
        std::collections::BTreeMap::new();
    for reg in inventory::iter::<PermissionRegistration>() {
        let code = reg.code.trim();
        if code.is_empty() {
            continue;
        }
        let group = {
            let g = reg.group.trim();
            if g.is_empty() {
                flystem_seaorm_core::permission::permission_group(code)
            } else {
                g
            }
        };
        let desc = reg.description.trim();
        map.entry(code.to_string())
            .and_modify(|existing| {
                if existing.description.is_empty() && !desc.is_empty() {
                    existing.description = desc.to_string();
                }
                if (existing.group.is_empty() || existing.group == "default") && !group.is_empty() {
                    existing.group = group.to_string();
                }
            })
            .or_insert_with(|| PermissionInfo {
                code: code.to_string(),
                group: group.to_string(),
                description: desc.to_string(),
            });
    }
    map.into_values().collect()
}

/// 自动同步全部已自注册实体的数据库表结构（支持 PostgreSQL / SQLite / MySQL）。
pub async fn sync_registered_schemas(db: &DatabaseConnection) -> Result<(), DbErr> {
    let regs = registered_entities();
    let mut has_any = false;
    let mut builder = db.get_schema_builder();
    for reg in regs {
        if let Some(register_fn) = reg.schema_fn {
            builder = register_fn(builder);
            has_any = true;
        }
    }
    if has_any {
        builder.apply(db).await?;
    }
    Ok(())
}

/// 收集所有已自注册的领域列表（按 `domain` 字典序排序，输出稳定）。
pub fn registered_entities() -> Vec<&'static CrudRegistration> {
    let mut items: Vec<&'static CrudRegistration> = inventory::iter::<CrudRegistration>().collect();
    items.sort_by_key(|r| r.domain);
    items
}

/// 汇总返回全部已自注册实体的 [`QueryMeta`]（框架无关）。
pub fn auto_meta_all() -> Vec<QueryMeta> {
    registered_entities()
        .into_iter()
        .map(|r| (r.meta_fn)())
        .collect()
}

/// 拼接运行期路由前缀与子路径（如 `"/api"` + `"/books"` → `"/api/books"`，`""` + `"/books"` → `"/books"`）。
pub fn join_route(prefix: &str, sub: &str) -> String {
    let p = prefix.trim().trim_matches('/');
    let s = sub.trim().trim_matches('/');
    match (p.is_empty(), s.is_empty()) {
        (true, true) => "/".to_string(),
        (true, false) => format!("/{s}"),
        (false, true) => format!("/{p}"),
        (false, false) => format!("/{p}/{s}"),
    }
}

/// 自动汇聚全部自注册 CRUD 实体路由以及聚合 `_meta` 路由（返回无状态 `Router<()>`，可直接 `.merge()`）。
pub fn auto_router(auth: AuthState, route_prefix: &str, meta_route: &str) -> Router {
    let mut router = Router::<AuthState>::new();
    let prefix = route_prefix.trim().to_string();
    let trimmed_meta = meta_route.trim();
    if !trimmed_meta.is_empty() {
        let full_meta = join_route(&prefix, trimmed_meta);
        let prefix_for_meta = prefix.clone();
        router = router.route(
            &full_meta,
            get(move |user: CrudAuth| {
                let p = prefix_for_meta.clone();
                async move { handle_auto_meta(user, &p) }
            }),
        );
    }
    for reg in registered_entities() {
        let full_route = join_route(&prefix, reg.route);
        router = router.nest(&full_route, (reg.router_fn)());
    }
    if auth.auth_required {
        router = router.layer(axum::middleware::from_fn_with_state(
            auth.clone(),
            crate::auth::require_auth_middleware::<AuthState>,
        ));
    }
    router.with_state(auth)
}

fn handle_auto_meta(user: CrudAuth, route_prefix: &str) -> ApiResponse<Vec<QueryMeta>> {
    let is_admin = user.is_admin();
    let items = registered_entities()
        .into_iter()
        .filter(|reg| match reg.read_perm {
            Some(perm) => user.has_permission(perm),
            None => true,
        })
        .map(|reg| {
            let mut meta = (reg.meta_fn)().for_role(is_admin);
            meta.route = Some(join_route(route_prefix, reg.route));
            meta
        })
        .collect();
    ApiResponse::ok(items)
}

#[cfg(feature = "openapi")]
#[utoipa::path(
    get,
    path = "/_meta",
    tag = "_meta",
    responses(
        (status = 200, description = "聚合实体查询元信息列表", body = ApiResponse<Vec<QueryMeta>>)
    )
)]
#[allow(dead_code)]
fn auto_meta_openapi_stub() {}

#[cfg(feature = "openapi")]
#[derive(utoipa::OpenApi)]
#[openapi(
    tags((name = "_meta", description = "实体查询元信息")),
    paths(auto_meta_openapi_stub),
    components(schemas(QueryMeta))
)]
struct AutoMetaApiDoc;

/// 自动合并全部自注册实体的 `utoipa::openapi::OpenApi` 文档（含 `health`、`auth`、`_meta`、CRUD 及扩展片段），
/// 动态拼接运行期 `route_prefix` 并附加 `bearer_auth` 安全方案。
#[cfg(feature = "openapi")]
pub fn auto_openapi(route_prefix: &str) -> utoipa::openapi::OpenApi {
    auto_openapi_with_options(route_prefix, "/auth", Vec::new())
}

/// 完整版 OpenAPI 自动汇聚：按运行期配置精确合并 `health`、`auth`（若 `auth_route` 非空）、`_meta`、
/// 全部自注册 CRUD、全部 `OpenApiRegistration` 以及业务显式传入的 `extra_docs`。
#[cfg(feature = "openapi")]
pub fn auto_openapi_with_options(
    route_prefix: &str,
    auth_route: &str,
    extra_docs: Vec<utoipa::openapi::OpenApi>,
) -> utoipa::openapi::OpenApi {
    use utoipa::Modify;
    use utoipa::openapi::{InfoBuilder, OpenApiBuilder};

    let mut doc = OpenApiBuilder::new()
        .info(
            InfoBuilder::new()
                .title("Flystem CRUD API")
                .version(env!("CARGO_PKG_VERSION"))
                .build(),
        )
        .build();

    // 1. 业务前缀下的聚合 _meta 与全部自注册 CRUD 实体
    let mut prefixed = <AutoMetaApiDoc as utoipa::OpenApi>::openapi();
    for reg in registered_entities() {
        if let Some(f) = reg.openapi_fn {
            prefixed.merge(f());
        }
    }
    doc.merge(crate::openapi::prefix_paths(prefixed, route_prefix));

    // 2. 内置认证路由（按实际 route_prefix + auth_route 拼接；仅启用 `auth` feature 时存在）
    #[cfg(feature = "auth")]
    if !auth_route.trim().is_empty() {
        let full_auth = join_route(route_prefix, auth_route);
        doc.merge(crate::openapi::prefix_paths(crate::auth::openapi(), &full_auth));
    }
    #[cfg(not(feature = "auth"))]
    let _ = auth_route;

    // 3. 根路径健康检查探针（/healthz、/readyz）
    doc.merge(crate::server::health_openapi());

    // 4. 自注册的自定义 OpenAPI 片段与显式传入的扩展文档（如 system::openapi / storage::openapi）
    for reg in inventory::iter::<OpenApiRegistration>() {
        doc.merge((reg.openapi_fn)());
    }
    for extra in extra_docs {
        doc.merge(extra);
    }

    crate::openapi::BearerSecurityAddon.modify(&mut doc);
    doc
}

/// 自动挂载汇总后的 Swagger UI（如 `/api/_docs`）与 OpenAPI JSON（如 `/api/_openapi.json`）。
#[cfg(feature = "openapi")]
pub fn auto_swagger_router<S>(
    docs_path: &str,
    openapi_json_path: &str,
    route_prefix: &str,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    crate::openapi::swagger_router(docs_path, openapi_json_path, auto_openapi(route_prefix))
}

#[cfg(all(test, feature = "openapi"))]
mod tests {
    use super::*;

    #[test]
    fn auto_openapi_includes_health_auth_meta_and_extra_modules() {
        let mut extras = Vec::new();
        #[cfg(feature = "system")]
        extras.push(crate::system::openapi("/api/sys"));
        #[cfg(feature = "storage")]
        extras.push(crate::storage::openapi("/api/files"));

        let doc = auto_openapi_with_options("/api", "/auth", extras);
        let paths = &doc.paths.paths;
        assert!(paths.contains_key("/healthz"));
        assert!(paths.contains_key("/readyz"));
        assert!(paths.contains_key("/api/_meta"));
        assert!(paths.contains_key("/api/auth/login"));
        assert!(paths.contains_key("/api/auth/me"));
        assert!(paths.contains_key("/api/auth/users"));
        #[cfg(feature = "system")]
        {
            assert!(paths.contains_key("/api/sys/dict/types"));
            assert!(paths.contains_key("/api/sys/menus/my"));
            assert!(paths.contains_key("/api/sys/audit-logs"));
        }
        #[cfg(feature = "storage")]
        {
            assert!(paths.contains_key("/api/files/upload"));
            assert!(paths.contains_key("/api/files/{id}/download"));
        }
    }
}
