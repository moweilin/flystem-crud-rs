//! 基于 `utoipa` + `utoipa-swagger-ui` 的 OpenAPI / Swagger UI 基础设施。
//!
//! 启用 `flystem-axum` 的 `openapi` feature 后可用，配合 `flystem-codegen --openapi`
//! 一键挂载 Swagger UI（默认 `/api/_docs` 与 `/api/_openapi.json`），也支持合并业务手写 `OpenApi`。

use axum::Router;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::Modify;

pub use utoipa;
pub use utoipa_swagger_ui;

/// 自动向 OpenAPI 文档注册 `bearer_auth`（HTTP Bearer）安全方案。
pub struct BearerSecurityAddon;

impl Modify for BearerSecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer_auth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("Token")
                    .build(),
            ),
        );
    }
}

/// 将任意 `utoipa::openapi::OpenApi` 文档挂载为 Axum Swagger UI 路由。
///
/// 示例：`router.merge(flystem_axum::openapi::swagger_router("/api/_docs", "/api/_openapi.json", doc))`
pub fn swagger_router<S>(
    docs_path: &'static str,
    openapi_json_path: &'static str,
    doc: utoipa::openapi::OpenApi,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new().merge(utoipa_swagger_ui::SwaggerUi::new(docs_path).url(openapi_json_path, doc))
}
