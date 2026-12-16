//! 基于 `utoipa` 的 OpenAPI 3.1 + Swagger UI 基础设施（零编译期联网下载，离线/内网构建安全）。
//!
//! 启用 `flystem-axum` 的 `openapi` feature 后可用，配合 `flystem-codegen --openapi`
//! 一键挂载 Swagger UI（默认 `/api/_docs` 与 `/api/_openapi.json`），也支持合并业务手写 `OpenApi`。

use std::sync::Arc;

use axum::response::Html;
use axum::routing::get;
use axum::{Json, Router};
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::Modify;

pub use utoipa;

const DEFAULT_SWAGGER_CDN: &str = "https://unpkg.com/swagger-ui-dist@5";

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

/// 将任意 `utoipa::openapi::OpenApi` 文档挂载为 Axum OpenAPI JSON + Swagger UI 路由。
///
/// 可通过环境变量 `FLYSTEM_SWAGGER_UI_CDN` 覆盖前端资源地址（如内网静态目录 `/swagger-ui`）。
pub fn swagger_router<S>(
    docs_path: &'static str,
    openapi_json_path: &'static str,
    doc: utoipa::openapi::OpenApi,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    let doc_arc = Arc::new(doc);
    let cdn = std::env::var("FLYSTEM_SWAGGER_UI_CDN")
        .ok()
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SWAGGER_CDN.to_string());

    let html = Arc::new(render_swagger_html(openapi_json_path, &cdn));

    Router::new()
        .route(
            openapi_json_path,
            get({
                let doc = doc_arc.clone();
                move || {
                    let doc = doc.clone();
                    async move { Json((*doc).clone()) }
                }
            }),
        )
        .route(
            docs_path,
            get({
                let html = html.clone();
                move || {
                    let html = html.clone();
                    async move { Html((*html).clone()) }
                }
            }),
        )
}

fn render_swagger_html(openapi_json_path: &str, cdn: &str) -> String {
    format!(
        r##"<!DOCTYPE html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Flystem API — Swagger UI</title>
  <link rel="stylesheet" href="{cdn}/swagger-ui.css" />
  <style>body {{ margin: 0; background: #fafafa; }}</style>
</head>
<body>
  <div id="swagger-ui"></div>
  <script src="{cdn}/swagger-ui-bundle.js" crossorigin></script>
  <script src="{cdn}/swagger-ui-standalone-preset.js" crossorigin></script>
  <script>
    window.onload = function() {{
      window.ui = SwaggerUIBundle({{
        url: "{openapi_json_path}",
        dom_id: "#swagger-ui",
        deepLinking: true,
        presets: [SwaggerUIBundle.presets.apis, SwaggerUIStandalonePreset],
        layout: "StandaloneLayout"
      }});
    }};
  </script>
</body>
</html>"##
    )
}
