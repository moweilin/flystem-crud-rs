//! 统一 HTTP API 错误类型，自动实现 Axum [`IntoResponse`]。

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

/// 标准 JSON 错误响应：`{ "error": "<message>" }`。
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(serde_json::json!({ "error": self.message }))).into_response()
    }
}

impl From<sea_orm::DbErr> for ApiError {
    fn from(err: sea_orm::DbErr) -> Self {
        Self::internal(err.to_string())
    }
}

impl From<flystem_seaorm_core::crud::CrudError> for ApiError {
    fn from(err: flystem_seaorm_core::crud::CrudError) -> Self {
        use flystem_seaorm_core::crud::CrudError;
        match err {
            CrudError::BadRequest(m) => Self::bad_request(m),
            CrudError::NotFound(m) => Self::not_found(m),
            CrudError::Conflict(m) => Self::conflict(m),
            CrudError::Unauthorized(m) => Self::unauthorized(m),
            CrudError::Forbidden(m) => Self::forbidden(m),
            CrudError::Db(e) => Self::internal(e.to_string()),
            CrudError::Internal(m) => Self::internal(m),
        }
    }
}

#[cfg(feature = "auth")]
impl From<flystem_auth::AuthError> for ApiError {
    fn from(err: flystem_auth::AuthError) -> Self {
        use flystem_auth::AuthError;
        match err {
            AuthError::BadRequest(m) => Self::bad_request(m),
            AuthError::Unauthorized(m) => Self::unauthorized(m),
            AuthError::Forbidden(m) => Self::forbidden(m),
            AuthError::Conflict(m) => Self::conflict(m),
            AuthError::TooManyRequests(m) => Self::new(StatusCode::TOO_MANY_REQUESTS, m),
            AuthError::Internal(m) => Self::internal(m),
        }
    }
}

#[cfg(feature = "storage")]
impl From<flystem_storage::StorageError> for ApiError {
    fn from(err: flystem_storage::StorageError) -> Self {
        use flystem_storage::StorageError;
        match err {
            StorageError::BadRequest(m) => Self::bad_request(m),
            StorageError::NotFound(m) => Self::not_found(m),
            StorageError::TooLarge(max) => Self::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("文件大小超出限制（最大 {max} 字节）"),
            ),
            StorageError::Unsupported(m) => Self::bad_request(m),
            other => Self::internal(other.to_string()),
        }
    }
}

#[cfg(feature = "system")]
impl From<flystem_system::SystemError> for ApiError {
    fn from(err: flystem_system::SystemError) -> Self {
        use flystem_system::SystemError;
        match err {
            SystemError::BadRequest(m) => Self::bad_request(m),
            SystemError::NotFound(m) => Self::not_found(m),
            SystemError::Conflict(m) => Self::conflict(m),
            other => Self::internal(other.to_string()),
        }
    }
}
