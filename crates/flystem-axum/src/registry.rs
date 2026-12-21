//! 基于 `inventory` 的链接期 CRUD Handler / Meta / OpenAPI 自注册中心。
//!
//! 每个由 `flystem-codegen` 生成的 `<entity>/handler.rs`（以及手写业务 handler）只需调用
//! `flystem_axum::registry::inventory::submit! { CrudRegistration { ... } }`，
//! 应用启动时通过 [`auto_router`] / [`auto_meta_all`] / [`auto_swagger_router`] 自动汇聚，
//! 无需在 `main.rs` 中逐一手动注册路由或合并 OpenAPI 文档。

use axum::routing::get;
use axum::{Json, Router};
use flystem_seaorm_core::query::QueryMeta;
use sea_orm::{DatabaseConnection, DbErr, schema::SchemaBuilder};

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

fn handle_auto_meta(user: CrudAuth, route_prefix: &str) -> Json<Vec<QueryMeta>> {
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
    Json(items)
}

#[cfg(feature = "openapi")]
#[utoipa::path(
    get,
    path = "/_meta",
    tag = "_meta",
    responses(
        (status = 200, description = "聚合实体查询元信息列表", body = [QueryMeta])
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

/// 自动合并全部自注册实体的 `utoipa::openapi::OpenApi` 文档，动态拼接运行期 `route_prefix` 并附加 `bearer_auth` 安全方案。
#[cfg(feature = "openapi")]
pub fn auto_openapi(route_prefix: &str) -> utoipa::openapi::OpenApi {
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

    doc.merge(<AutoMetaApiDoc as utoipa::OpenApi>::openapi());

    for reg in registered_entities() {
        if let Some(f) = reg.openapi_fn {
            doc.merge(f());
        }
    }

    let p = route_prefix.trim().trim_matches('/');
    if !p.is_empty() {
        let old_paths = std::mem::take(&mut doc.paths.paths);
        for (path, item) in old_paths {
            doc.paths.paths.insert(join_route(p, &path), item);
        }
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
