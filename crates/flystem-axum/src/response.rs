//! 统一 HTTP API 响应信封 [`ApiResponse<T>`]，受 `envelope` Cargo feature 门控：
//!
//! - **开启 `envelope` feature**：
//!   - 成功响应：`{ "code": 0, "message": "ok", "data": T }`；
//!   - 无返回值（[`ApiResponse::empty()`]）：HTTP 200 `{ "code": 0, "message": "ok", "data": null }`；
//!   - OpenAPI Schema 精确描述 `{ code, message, data: T }`。
//! - **关闭 `envelope` feature（默认）**：
//!   - 成功响应：透明输出原始 `T`；
//!   - 无返回值（[`ApiResponse::empty()`]）：HTTP 204 `No Content`；
//!   - OpenAPI Schema 透明委托给 `T`。

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

/// 空数据占位类型（用于 `EmptyResponse = ApiResponse<Option<EmptyData>>`，序列化 `None` 为 `null` 且兼容 `utoipa::ToSchema`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EmptyData {}

/// 无数据载荷的统一空响应类型别名（`envelope` 开启时为 `data: null`，关闭时为 HTTP 204）。
pub type EmptyResponse = ApiResponse<Option<EmptyData>>;

/// 统一 HTTP API 响应包装器。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(all(feature = "openapi", feature = "envelope"), derive(utoipa::ToSchema))]
pub struct ApiResponse<T> {
    pub code: i32,
    pub message: String,
    pub data: T,
    #[serde(skip)]
    status: StatusCode,
    #[serde(skip)]
    #[allow(dead_code)]
    is_empty: bool,
}

impl<T> ApiResponse<T> {
    /// HTTP 200 成功响应（`code = 0`, `message = "ok"`）。
    pub fn ok(data: T) -> Self {
        Self {
            code: 0,
            message: "ok".to_string(),
            data,
            status: StatusCode::OK,
            is_empty: false,
        }
    }

    /// HTTP 201 创建成功响应（`code = 0`, `message = "ok"`）。
    pub fn created(data: T) -> Self {
        Self {
            code: 0,
            message: "ok".to_string(),
            data,
            status: StatusCode::CREATED,
            is_empty: false,
        }
    }

    /// HTTP 200 成功响应并自定义 `message`。
    pub fn ok_message(data: T, message: impl Into<String>) -> Self {
        Self {
            code: 0,
            message: message.into(),
            data,
            status: StatusCode::OK,
            is_empty: false,
        }
    }

    /// 覆盖底层 HTTP 状态码。
    pub fn with_status(mut self, status: StatusCode) -> Self {
        self.status = status;
        self
    }

    /// 覆盖业务码（默认 `0`）。
    pub fn with_code(mut self, code: i32) -> Self {
        self.code = code;
        self
    }
}

impl ApiResponse<Option<EmptyData>> {
    /// 无返回值操作的标准响应（`DELETE`、登出等）：
    /// - `envelope` 开启：HTTP 200 `{ "code": 0, "message": "ok", "data": null }`；
    /// - `envelope` 关闭：HTTP 204 `No Content`。
    pub fn empty() -> Self {
        Self {
            code: 0,
            message: "ok".to_string(),
            data: None,
            status: StatusCode::OK,
            is_empty: true,
        }
    }
}

impl<T: Serialize> IntoResponse for ApiResponse<T> {
    fn into_response(self) -> Response {
        #[cfg(feature = "envelope")]
        {
            (self.status, Json(self)).into_response()
        }
        #[cfg(not(feature = "envelope"))]
        {
            if self.is_empty {
                StatusCode::NO_CONTENT.into_response()
            } else {
                (self.status, Json(self.data)).into_response()
            }
        }
    }
}

#[cfg(all(feature = "openapi", not(feature = "envelope")))]
impl<T: utoipa::ToSchema> utoipa::PartialSchema for ApiResponse<T> {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        T::schema()
    }
}

#[cfg(all(feature = "openapi", not(feature = "envelope")))]
impl<T: utoipa::ToSchema> utoipa::ToSchema for ApiResponse<T> {
    fn name() -> std::borrow::Cow<'static, str> {
        T::name()
    }

    fn schemas(
        schemas: &mut Vec<(
            String,
            utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
        )>,
    ) {
        T::schemas(schemas);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ApiError;
    use axum::body::to_bytes;

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f)
    }

    #[test]
    fn api_response_and_error_follow_envelope_feature() {
        block_on(async {
            let ok_resp = ApiResponse::ok(serde_json::json!({ "id": 1 })).into_response();
            assert_eq!(ok_resp.status(), StatusCode::OK);
            let ok_bytes = to_bytes(ok_resp.into_body(), 1024 * 64).await.unwrap();
            let ok_json: serde_json::Value = serde_json::from_slice(&ok_bytes).unwrap();

            let empty_resp = ApiResponse::empty().into_response();
            let err_resp = ApiError::unauthorized("请先登录")
                .with_code(40101)
                .into_response();
            assert_eq!(err_resp.status(), StatusCode::UNAUTHORIZED);
            let err_bytes = to_bytes(err_resp.into_body(), 1024 * 64).await.unwrap();
            let err_json: serde_json::Value = serde_json::from_slice(&err_bytes).unwrap();

            #[cfg(feature = "envelope")]
            {
                assert_eq!(ok_json["code"], 0);
                assert_eq!(ok_json["message"], "ok");
                assert_eq!(ok_json["data"]["id"], 1);

                assert_eq!(empty_resp.status(), StatusCode::OK);
                let empty_bytes = to_bytes(empty_resp.into_body(), 1024 * 64).await.unwrap();
                let empty_json: serde_json::Value = serde_json::from_slice(&empty_bytes).unwrap();
                assert_eq!(empty_json["code"], 0);
                assert_eq!(empty_json["message"], "ok");
                assert!(empty_json["data"].is_null());

                assert_eq!(err_json["code"], 40101);
                assert_eq!(err_json["message"], "请先登录");
                assert!(err_json["data"].is_null());
            }

            #[cfg(not(feature = "envelope"))]
            {
                assert_eq!(ok_json["id"], 1);
                assert!(ok_json.get("code").is_none());
                assert_eq!(empty_resp.status(), StatusCode::NO_CONTENT);
                assert_eq!(err_json["error"], "请先登录");
            }
        });
    }
}
