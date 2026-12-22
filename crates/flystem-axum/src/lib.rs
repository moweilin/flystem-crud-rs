//! Axum 0.8 通用基础设施与领域路由适配层。
//!
//! - [`config::ServerConfig`]：HTTP 服务配置段（含 CORS / 限流 / 幂等 TTL）。
//! - [`error::ApiError`]：统一 JSON 错误响应（`{ "error": "..." }`）。
//! - [`pagination::PageQuery`] / [`pagination::PageResponse`]：通用分页参数与响应体。
//! - [`server`]：优雅停机、`X-Request-Id` 中间件、`/healthz` & `/readyz` 探针与可配置 CORS。
//! - [`rate_limit`]：轻量级内存滑窗每 IP 限流器与中间件。
//! - [`idempotency`]：基于 `Idempotency-Key` 的防重复提交中间件（进行中 409 拦截 + 已完成响应重放）。
//! - [`auth`] / [`storage`] / [`system`] / [`spa`]：开箱即用领域路由与静态托管。

extern crate self as flystem_axum;

pub mod config;
pub mod error;
pub mod idempotency;
pub mod pagination;
pub mod rate_limit;
pub mod response;
pub mod server;

#[cfg(feature = "auth")]
pub mod app;

pub mod auth;
pub mod registry;

#[cfg(feature = "static-files")]
pub mod spa;

#[cfg(feature = "storage")]
pub mod storage;

#[cfg(feature = "system")]
pub mod system;

#[cfg(feature = "openapi")]
pub mod openapi;

#[cfg(feature = "auth")]
pub use app::FlystemApp;
pub use flystem_seaorm_macros::{flystem_module_name, require_permission};
pub use config::ServerConfig;
pub use error::ApiError;
pub use idempotency::{idempotency_middleware, IdempotencyStore};
pub use pagination::{PageQuery, PageResponse};
pub use rate_limit::{rate_limit_middleware, RateLimiter};
pub use response::{ApiResponse, EmptyData, EmptyResponse};
pub use server::{
    build_cors_layer, health_router, request_id_middleware, serve_with_graceful_shutdown,
};

/// 批量手动注册权限码到全站权限目录（`inventory`），适用于纯前端/菜单/按钮级权限（无需绑定后端 handler）。
///
/// 用法：
/// ```ignore
/// flystem_axum::register_permissions! {
///     "dashboard:overview:view" => ("dashboard", "查看运行总览看板"),
///     "report:sales:export_ui"  => ("report", "导出销售报表按钮"),
/// }
/// ```
#[macro_export]
macro_rules! register_permissions {
    ( $( $code:expr => ( $group:expr, $desc:expr ) ),* $(,)? ) => {
        $(
            $crate::registry::inventory::submit! {
                $crate::registry::PermissionRegistration::new($code, $group, $desc)
            }
        )*
    };
}

/// 挂载由 `flystem-codegen-build` 在 `OUT_DIR` 中生成的 CRUD 入口模块，无需单独维护 `src/crud.rs`。
///
/// 用法：
/// - `flystem_axum::include_crud!();`（默认暴露为 `pub mod crud`）
/// - `flystem_axum::include_crud!(biz);`（自定义模块名 `pub mod biz`）
#[macro_export]
macro_rules! include_crud {
    () => {
        $crate::include_crud!(crud);
    };
    ($mod_name:ident) => {
        #[allow(dead_code, unused_imports)]
        pub mod $mod_name {
            include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs"));
        }
    };
}
