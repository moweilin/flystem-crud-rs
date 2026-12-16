//! `flystem-ffi`：供 `flystem-codegen` 生成的 Rust `cdylib` 使用的统一 C ABI 运行时。
//!
//! 核心特性：
//! - 通过 SeaORM `ProxyDatabase` 回调 Java JDBC 连接，天然复用 Spring `@Transactional` 与连接池；
//! - 使用 `thread_local!` 单线程 `current_thread` Tokio Runtime 执行异步 CRUD，保证所有 SQL 回调在
//!   调用方 Java 线程上同步触发，不发生跨线程调度；
//! - 统一 JSON 请求/响应信封与 `catch_unwind` panic 隔离，杜绝跨 FFI 边界 UB。

#![deny(unsafe_op_in_unsafe_fn)]

pub mod protocol;
pub mod proxy;

use std::ffi::{CStr, CString, c_char, c_void};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};

use flystem_seaorm_core::crud::CrudError;
use sea_orm::DatabaseConnection;

pub use protocol::{FfiRequest, FfiResponse, SqlProxyRequest, SqlProxyResponse, TypedValue};
pub use proxy::{FreeCallback, JdbcProxyDatabase, SqlCallback, connect_jdbc_proxy, parse_backend};

thread_local! {
    static LOCAL_RT: tokio::runtime::Runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("failed to initialize thread-local tokio current_thread runtime");
}

/// 在当前调用线程同步运行 Future，确保 Java `ThreadLocal`（如 Spring 事务上下文）无缝生效。
pub fn block_on_same_thread<F: Future>(fut: F) -> F::Output {
    LOCAL_RT.with(|rt| rt.block_on(fut))
}

/// 统一执行一次 FFI CRUD 分发调用，并将结果封装为 NUL 结尾 UTF-8 JSON C 字符串。
///
/// # Safety
/// - `backend` 和 `req_json` 必须是指向有效 NUL 结尾 UTF-8 C 字符串的非空指针；
/// - `sql_cb` 必须是有效的 C 函数指针；
/// - 返回的指针必须通过 [`free_c_string`] 释放。
pub unsafe fn execute_ffi_call<F, Fut>(
    backend: *const c_char,
    req_json: *const c_char,
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: *mut c_void,
    dispatcher: F,
) -> *mut c_char
where
    F: FnOnce(DatabaseConnection, FfiRequest) -> Fut,
    Fut: Future<Output = Result<serde_json::Value, CrudError>>,
{
    let response = match catch_unwind(AssertUnwindSafe(|| {
        let backend_str = unsafe { read_c_str(backend, "backend") }?;
        let req_str = unsafe { read_c_str(req_json, "req_json") }?;
        let req: FfiRequest = serde_json::from_str(req_str)
            .map_err(|e| CrudError::bad_request(format!("无效的请求 JSON: {e}")))?;
        block_on_same_thread(async move {
            let db = connect_jdbc_proxy(backend_str, sql_cb, free_cb, ctx).await?;
            dispatcher(db, req).await
        })
    })) {
        Ok(Ok(data)) => FfiResponse::ok(data),
        Ok(Err(err)) => FfiResponse::from_crud_error(err),
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "Rust FFI 内部发生未知 panic".to_string()
            };
            FfiResponse::err("PANIC", msg)
        }
    };

    into_c_string(&response)
}

/// 释放由 [`execute_ffi_call`] 返回的 C 字符串。
///
/// # Safety
/// `ptr` 必须是由 [`execute_ffi_call`] 分配且尚未释放的指针（允许传入空指针）。
pub unsafe fn free_c_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}

unsafe fn read_c_str<'a>(ptr: *const c_char, name: &str) -> Result<&'a str, CrudError> {
    if ptr.is_null() {
        return Err(CrudError::bad_request(format!("参数 `{name}` 不能为空指针")));
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|e| CrudError::bad_request(format!("参数 `{name}` 不是合法 UTF-8: {e}")))
}

fn into_c_string(resp: &FfiResponse) -> *mut c_char {
    let json = serde_json::to_string(resp).unwrap_or_else(|_| {
        r#"{"ok":false,"code":"INTERNAL","message":"failed to serialize FfiResponse"}"#.to_string()
    });
    let sanitized = json.replace('\0', "");
    CString::new(sanitized)
        .expect("sanitized JSON cannot contain NUL")
        .into_raw()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::{ConnectionTrait, Statement};
    use std::collections::BTreeMap;

    unsafe extern "C" fn mock_sql_cb(_ctx: *mut c_void, req_json: *const c_char) -> *mut c_char {
        let req_str = unsafe { CStr::from_ptr(req_json) }.to_str().unwrap();
        let req: SqlProxyRequest = serde_json::from_str(req_str).unwrap();
        let resp = match req.op.as_str() {
            "query" => {
                let mut row = BTreeMap::new();
                row.insert("id".to_string(), TypedValue::I64(42));
                row.insert("title".to_string(), TypedValue::String("hello-ffi".into()));
                SqlProxyResponse {
                    ok: true,
                    rows: Some(vec![row]),
                    rows_affected: None,
                    last_insert_id: None,
                    error: None,
                }
            }
            "execute" => SqlProxyResponse {
                ok: true,
                rows: None,
                rows_affected: Some(1),
                last_insert_id: Some(7),
                error: None,
            },
            _ => SqlProxyResponse {
                ok: true,
                rows: None,
                rows_affected: None,
                last_insert_id: None,
                error: None,
            },
        };
        CString::new(serde_json::to_string(&resp).unwrap())
            .unwrap()
            .into_raw()
    }

    unsafe extern "C" fn mock_free_cb(ptr: *mut c_char) {
        if !ptr.is_null() {
            unsafe {
                let _ = CString::from_raw(ptr);
            }
        }
    }

    #[test]
    fn proxy_database_query_and_execute_roundtrip_on_same_thread() {
        let caller_tid = std::thread::current().id();
        let backend = CString::new("postgres").unwrap();
        let req = CString::new(
            serde_json::to_string(&FfiRequest {
                entity: "demo".into(),
                action: "get".into(),
                actor_id: None,
                payload: serde_json::json!({ "id": 42 }),
            })
            .unwrap(),
        )
        .unwrap();

        let raw = unsafe {
            execute_ffi_call(
                backend.as_ptr(),
                req.as_ptr(),
                mock_sql_cb,
                Some(mock_free_cb),
                std::ptr::null_mut(),
                |db, _req| async move {
                    assert_eq!(std::thread::current().id(), caller_tid);
                    let row = db
                        .query_one_raw(Statement::from_string(
                            sea_orm::DatabaseBackend::Postgres,
                            "SELECT id, title FROM demo WHERE id = 42",
                        ))
                        .await?
                        .expect("row");
                    let id: i64 = row.try_get("", "id")?;
                    let title: String = row.try_get("", "title")?;
                    let exec_res = db
                        .execute_raw(Statement::from_string(
                            sea_orm::DatabaseBackend::Postgres,
                            "UPDATE demo SET title = 'ok' WHERE id = 42",
                        ))
                        .await?;
                    Ok(serde_json::json!({
                        "id": id,
                        "title": title,
                        "affected": exec_res.rows_affected(),
                    }))
                },
            )
        };

        let resp_str = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { free_c_string(raw) };
        let parsed: FfiResponse = serde_json::from_str(&resp_str).unwrap();
        assert!(parsed.ok);
        let data = parsed.data.unwrap();
        assert_eq!(data["id"], 42);
        assert_eq!(data["title"], "hello-ffi");
        assert_eq!(data["affected"], 1);
    }

    #[test]
    fn execute_ffi_call_catches_panic_and_errors() {
        let backend = CString::new("sqlite").unwrap();
        let req = CString::new(r#"{"entity":"demo","action":"boom"}"#).unwrap();

        let raw = unsafe {
            execute_ffi_call(
                backend.as_ptr(),
                req.as_ptr(),
                mock_sql_cb,
                Some(mock_free_cb),
                std::ptr::null_mut(),
                |_db, _req| async move {
                    panic!("simulated panic");
                    #[allow(unreachable_code)]
                    Ok(serde_json::Value::Null)
                },
            )
        };
        let resp_str = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { free_c_string(raw) };
        let parsed: FfiResponse = serde_json::from_str(&resp_str).unwrap();
        assert!(!parsed.ok);
        assert_eq!(parsed.code.as_deref(), Some("PANIC"));
        assert!(parsed.message.unwrap().contains("simulated panic"));
    }
}
