//! 进程内 Axum Router-over-FFI 桥接层（启用 `feature = "http"` 时编译）。
//!
//! - 零独立进程、零本地端口、零 Hyper/TCP 监听；
//! - 将 Java Web 收到的原始 HTTP 请求（method/uri/headers/body + `FfiAuthContext`）
//!   经单次 FFI Downcall 喂给 Rust `axum::Router`；
//! - 数据库强制走 `ProxyDatabaseConnection` 回调 Java JDBC，事务由 SeaORM 自行管理；
//! - `FfiAuthContext` 自动注入 `axum::http::Request::extensions()` 供任意 Handler 提取。

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::str::FromStr;

use axum::Router;
use axum::body::Body;
use base64::Engine as _;
use flystem_seaorm_core::crud::CrudError;
use http::{HeaderName, HeaderValue, Method, Request};
use http_body_util::BodyExt as _;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use tower_service::Service as _;

use crate::protocol::FfiAuthContext;
use crate::proxy::{FreeCallback, SqlCallback, connect_jdbc_proxy};

/// 跨 FFI 透传的原始 HTTP 请求信封。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpFfiRequest {
    pub method: String,
    pub uri: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body_base64: Option<String>,
    #[serde(default)]
    pub auth: Option<FfiAuthContext>,
}

/// 跨 FFI 返回的原始 HTTP 响应信封。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpFfiResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body_base64: String,
}

impl HttpFfiResponse {
    fn internal_error(msg: impl Into<String>) -> Self {
        let body = serde_json::json!({
            "code": "INTERNAL",
            "message": msg.into(),
        })
        .to_string();
        Self {
            status: 500,
            headers: vec![("content-type".into(), "application/json".into())],
            body_base64: base64::engine::general_purpose::STANDARD.encode(body.as_bytes()),
        }
    }

    fn bad_request(msg: impl Into<String>) -> Self {
        let body = serde_json::json!({
            "code": "BAD_REQUEST",
            "message": msg.into(),
        })
        .to_string();
        Self {
            status: 400,
            headers: vec![("content-type".into(), "application/json".into())],
            body_base64: base64::engine::general_purpose::STANDARD.encode(body.as_bytes()),
        }
    }
}

/// 在当前 Java 调用线程上执行一次 Axum Router-over-FFI 调用，返回 NUL 结尾 UTF-8 JSON（[`HttpFfiResponse`]）。
///
/// # Safety
/// - `backend` 与 `req_json` 必须为非空有效 UTF-8 C 字符串；
/// - `sql_cb` 必须为有效函数指针；
/// - 返回的指针必须通过 [`crate::free_c_string`] 释放。
pub unsafe fn execute_http_call<F>(
    backend: *const c_char,
    req_json: *const c_char,
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: *mut c_void,
    build_router: F,
) -> *mut c_char
where
    F: FnOnce(DatabaseConnection) -> Router,
{
    let response = match catch_unwind(AssertUnwindSafe(|| {
        let backend_str = unsafe { read_c_str(backend, "backend") }?;
        let req_str = unsafe { read_c_str(req_json, "req_json") }?;
        let http_req: HttpFfiRequest = serde_json::from_str(req_str)
            .map_err(|e| CrudError::bad_request(format!("无效的 HttpFfiRequest JSON: {e}")))?;

        futures_executor::block_on(async move {
            let db = connect_jdbc_proxy(backend_str, sql_cb, free_cb, ctx).await?;
            let mut router = build_router(db);
            let axum_req = build_axum_request(http_req)?;
            let resp = router
                .call(axum_req)
                .await
                .map_err(|e| CrudError::internal(format!("Axum router error: {e}")))?;

            let status = resp.status().as_u16();
            let mut headers = Vec::new();
            for (k, v) in resp.headers() {
                if let Ok(val) = v.to_str() {
                    headers.push((k.as_str().to_string(), val.to_string()));
                }
            }
            let collected = resp
                .into_body()
                .collect()
                .await
                .map_err(|e| CrudError::internal(format!("failed to read Axum body: {e}")))?;
            let body_bytes = collected.to_bytes();

            Ok::<HttpFfiResponse, CrudError>(HttpFfiResponse {
                status,
                headers,
                body_base64: base64::engine::general_purpose::STANDARD.encode(&body_bytes),
            })
        })
    })) {
        Ok(Ok(resp)) => resp,
        Ok(Err(CrudError::BadRequest(msg))) => HttpFfiResponse::bad_request(msg),
        Ok(Err(err)) => HttpFfiResponse::internal_error(err.to_string()),
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "Rust HTTP FFI 内部发生未知 panic".to_string()
            };
            HttpFfiResponse::internal_error(msg)
        }
    };

    let json = serde_json::to_string(&response)
        .unwrap_or_else(|e| format!(r#"{{"status":500,"headers":[],"body_base64":"{}"}}"#,
            base64::engine::general_purpose::STANDARD.encode(e.to_string().as_bytes())));
    CString::new(json)
        .unwrap_or_else(|_| CString::new(r#"{"status":500,"headers":[],"body_base64":""}"#).expect("static"))
        .into_raw()
}

fn build_axum_request(req: HttpFfiRequest) -> Result<Request<Body>, CrudError> {
    let method = Method::from_str(&req.method)
        .map_err(|e| CrudError::bad_request(format!("无效的 HTTP method `{}`: {e}", req.method)))?;
    let mut builder = Request::builder().method(method).uri(&req.uri);
    for (k, v) in req.headers {
        if let (Ok(name), Ok(val)) = (HeaderName::from_str(&k), HeaderValue::from_str(&v)) {
            builder = builder.header(name, val);
        }
    }
    let body_bytes = match req.body_base64 {
        Some(ref b64) if !b64.is_empty() => base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| CrudError::bad_request(format!("无效的 body_base64: {e}")))?,
        _ => Vec::new(),
    };
    let mut axum_req = builder
        .body(Body::from(body_bytes))
        .map_err(|e| CrudError::bad_request(format!("构造 Axum Request 失败: {e}")))?;
    let auth = req.auth.unwrap_or_default();
    axum_req
        .extensions_mut()
        .insert(auth.to_forwarded_principal());
    axum_req.extensions_mut().insert(auth);
    Ok(axum_req)
}

unsafe fn read_c_str<'a>(ptr: *const c_char, name: &str) -> Result<&'a str, CrudError> {
    if ptr.is_null() {
        return Err(CrudError::bad_request(format!("参数 `{name}` 不能为空指针")));
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|e| CrudError::bad_request(format!("参数 `{name}` 不是合法 UTF-8: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Extension;
    use axum::routing::{get, post};
    use axum::{Json, http::StatusCode};

    unsafe extern "C" fn noop_sql_cb(_ctx: *mut c_void, _req: *const c_char) -> *mut c_char {
        CString::new(r#"{"ok":true,"rows":[]}"#).unwrap().into_raw()
    }

    unsafe extern "C" fn free_cb(ptr: *mut c_char) {
        if !ptr.is_null() {
            unsafe {
                let _ = CString::from_raw(ptr);
            }
        }
    }

    fn test_user_id() -> crate::UserId {
        #[cfg(feature = "user-id-i64")]
        {
            10086_i64
        }
        #[cfg(feature = "user-id-string")]
        {
            "emp-10086".to_string()
        }
        #[cfg(not(any(feature = "user-id-i64", feature = "user-id-string")))]
        {
            uuid::Uuid::now_v7()
        }
    }

    #[test]
    fn axum_router_over_ffi_handles_routes_and_auth_extension() {
        let backend = CString::new("mysql").unwrap();
        let uid = test_user_id();
        let req_payload = HttpFfiRequest {
            method: "POST".into(),
            uri: "/api/rust/echo?tag=v1".into(),
            headers: vec![("content-type".into(), "application/json".into())],
            body_base64: Some(
                base64::engine::general_purpose::STANDARD.encode(br#"{"msg":"hello"}"#),
            ),
            auth: Some(FfiAuthContext {
                auth_required: true,
                user_id: Some(uid.clone()),
                username: Some("alice".into()),
                permissions: vec!["demo:echo:write".into()],
                ..Default::default()
            }),
        };
        let req_c = CString::new(serde_json::to_string(&req_payload).unwrap()).unwrap();

        let raw = unsafe {
            execute_http_call(
                backend.as_ptr(),
                req_c.as_ptr(),
                noop_sql_cb,
                Some(free_cb),
                std::ptr::null_mut(),
                |_db| {
                    Router::new()
                        .route(
                            "/api/rust/echo",
                            post(
                                |Extension(auth): Extension<FfiAuthContext>,
                                 Json(body): Json<serde_json::Value>| async move {
                                    if auth.require_permission("demo:echo:write").is_err() {
                                        return (
                                            StatusCode::FORBIDDEN,
                                            Json(serde_json::json!({"error": "forbidden"})),
                                        );
                                    }
                                    (
                                        StatusCode::CREATED,
                                        Json(serde_json::json!({
                                            "user": auth.username,
                                            "echo": body["msg"],
                                        })),
                                    )
                                },
                            ),
                        )
                        .route("/api/rust/ping", get(|| async { "pong" }))
                },
            )
        };

        let resp_str = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { crate::free_c_string(raw) };

        let parsed: HttpFfiResponse = serde_json::from_str(&resp_str).unwrap();
        assert_eq!(parsed.status, 201);
        let body = base64::engine::general_purpose::STANDARD
            .decode(&parsed.body_base64)
            .unwrap();
        let body_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body_json["user"], "alice");
        assert_eq!(body_json["echo"], "hello");
    }
}
