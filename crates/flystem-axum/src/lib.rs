//! Axum 0.8 通用基础设施与领域路由适配层。
//!
//! - [`config::ServerConfig`]：HTTP 服务配置段。
//! - [`error::ApiError`]：统一 JSON 错误响应（`{ "error": "..." }`），支持 `DbErr` / `AuthError` / `StorageError` / `SystemError` 自动转换。
//! - [`pagination::PageQuery`] / [`pagination::PageResponse`]：通用分页参数与响应体。
//! - [`auth`]（`auth` feature）：`AuthState`、`HasAuthState`、`CurrentUser`、`OptionalActor` 与 `auth::router()`。
//! - [`storage`]（`storage` feature）：`HasStorageState` 与 `storage::router()`（multipart 上传、下载、预签名、保留策略、GC）。
//! - [`system`]（`system` feature）：`SystemState`、`HasSystemState`、`system::router()` 与 `audit_middleware`。
//! - [`spa`]（`static-files` feature）：单进程前端静态产物托管与 SPA `index.html` fallback。

pub mod config;
pub mod error;
pub mod pagination;

#[cfg(feature = "auth")]
pub mod auth;

#[cfg(feature = "static-files")]
pub mod spa;

#[cfg(feature = "storage")]
pub mod storage;

#[cfg(feature = "system")]
pub mod system;

pub use config::ServerConfig;
pub use error::ApiError;
pub use pagination::{PageQuery, PageResponse};
