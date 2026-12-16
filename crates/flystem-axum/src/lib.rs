//! Axum 0.8 通用基础设施与认证适配层。
//!
//! - [`error::ApiError`]：统一 JSON 错误响应（`{ "error": "..." }`），支持 `DbErr` / `AuthError` 自动转换。
//! - [`pagination::PageQuery`] / [`pagination::PageResponse`]：通用分页参数与响应体。
//! - [`auth`]（默认启用 `auth` feature）：`AuthState`、`HasAuthState`、`CurrentUser`、`OptionalActor` 提取器与开箱即用的 `auth::router()`。
//! - [`spa`]（默认启用 `static-files` feature）：前端静态产物目录自动探测与 SPA `index.html` fallback 托管。

pub mod config;
pub mod error;
pub mod pagination;

#[cfg(feature = "auth")]
pub mod auth;

#[cfg(feature = "static-files")]
pub mod spa;

pub use config::ServerConfig;
pub use error::ApiError;
pub use pagination::{PageQuery, PageResponse};
