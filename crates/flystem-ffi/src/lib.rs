//! `flystem-ffi`：供 `flystem-codegen` 生成的 Rust `cdylib` 使用的统一 C ABI 运行时。
//!
//! 核心特性（双通道并存，SQL 统一经 SeaORM `ProxyDatabase` 回调 Java JDBC 提交）：
//! - **SeaORM 仅启用 `proxy` feature**：零原生 `sqlx` 驱动与连接池，全部 SQL 委托给 Java JDBC；
//! - **通道 A（同线程零开销同步执行）**：基于 `std::task` 单次同步 `poll`（零 OS 线程、零 `thread_local!`
//!   Tokio Runtime 泄漏），保证所有 SQL 回调在调用方 Java 线程上同步触发，天然复用 Spring `@Transactional`；
//! - **通道 B（Java 托管 Tokio 多线程 Runtime）**：按需经 [`flystem_rt_init`] / [`flystem_rt_shutdown`]
//!   管理生命周期，通过 `on_thread_start` / `on_thread_stop` 将活跃线程数实时回同步给 Java 共享配额池；
//! - 统一 JSON 请求/响应信封与 `catch_unwind` panic 隔离，杜绝跨 FFI 边界 UB。

#![deny(unsafe_op_in_unsafe_fn)]

pub mod protocol;
pub mod proxy;
pub mod runtime;
#[cfg(feature = "http")]
pub mod http_bridge;

use std::ffi::{CStr, CString, c_char, c_void};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use flystem_seaorm_core::crud::CrudError;
use sea_orm::DatabaseConnection;

#[cfg(feature = "http")]
pub use http_bridge::{HttpFfiRequest, HttpFfiResponse, execute_http_call};
pub use protocol::{
    UserId, FfiAuthContext, FfiRequest, FfiResponse, SqlProxyRequest, SqlProxyResponse,
    TenantId, TypedValue,
};
pub use proxy::{FreeCallback, JdbcProxyDatabase, SqlCallback, connect_jdbc_proxy, parse_backend};
pub use runtime::{
    RuntimeConfig, ThreadCountCallback, active_thread_count, flystem_rt_active_threads,
    flystem_rt_init, flystem_rt_shutdown, init_runtime, runtime_handle, shutdown_runtime,
    spawn_proxy_task,
};

fn noop_waker() -> Waker {
    const VTABLE: RawWakerVTable = RawWakerVTable::new(
        |ptr| RawWaker::new(ptr, &VTABLE),
        |_| {},
        |_| {},
        |_| {},
    );
    unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
}

/// 通道 A：在当前 Java 调用线程上零线程/零 Reactor 同步执行 Future（专用于 `ProxyDatabase` 同步回调）。
///
/// 若 Future 返回 `Poll::Pending`（误用了需要异步 Reactor 的操作），立即 Fail-Fast 返回明确错误。
pub fn block_on_same_thread<F: Future>(fut: F) -> Result<F::Output, CrudError> {
    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(val) => Ok(val),
        Poll::Pending => Err(CrudError::internal(
            "通道 A 运行在 Java 同步调用线程上且无异步 Reactor，禁止 await 外部异步挂起操作；异步任务请使用通道 B (flystem_rt_init)",
        )),
    }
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
        })?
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
                auth: None,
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

    #[test]
    fn channel_a_fails_fast_on_pending_future() {
        struct PendingOnce;
        impl Future for PendingOnce {
            type Output = Result<serde_json::Value, CrudError>;
            fn poll(self: std::pin::Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
                Poll::Pending
            }
        }
        let err = block_on_same_thread(PendingOnce).unwrap_err();
        assert_eq!(err.code(), "INTERNAL");
        assert!(err.to_string().contains("无异步 Reactor"));
    }

    #[test]
    fn channel_b_managed_runtime_reports_thread_growth_reclaim_and_shutdown() {
        use std::sync::{Arc, Mutex};

        let history = Arc::new(Mutex::new(Vec::<usize>::new()));
        let ctx_ptr = Arc::as_ptr(&history) as *mut c_void;

        unsafe extern "C" fn on_threads(ctx: *mut c_void, count: usize) {
            let log = unsafe { &*(ctx as *const Mutex<Vec<usize>>) };
            if let Ok(mut guard) = log.lock() {
                guard.push(count);
            }
        }

        let rc = unsafe { flystem_rt_init(2, 8, 1, Some(on_threads), ctx_ptr) };
        assert_eq!(rc, 0);

        // 触发一个 ProxyDatabase 异步任务 + blocking 线程
        let handle = runtime_handle().expect("managed runtime handle");
        let jh = spawn_proxy_task(
            "postgres".to_string(),
            mock_sql_cb,
            Some(mock_free_cb),
            std::ptr::null_mut(),
            |db| async move {
                let row = db
                    .query_one_raw(Statement::from_string(
                        sea_orm::DatabaseBackend::Postgres,
                        "SELECT id FROM demo",
                    ))
                    .await?
                    .expect("row");
                let id: i64 = row.try_get("", "id")?;
                Ok(serde_json::json!({ "id": id }))
            },
        )
        .unwrap();
        let val = handle.block_on(jh).unwrap().unwrap();
        assert_eq!(val["id"], 42);

        // 触发 2 个 blocking 任务拉高线程数，然后等待 keep_alive (1s) 回收
        handle.block_on(async {
            let b1 = tokio::task::spawn_blocking(|| {
                std::thread::sleep(std::time::Duration::from_millis(60));
            });
            let b2 = tokio::task::spawn_blocking(|| {
                std::thread::sleep(std::time::Duration::from_millis(60));
            });
            let _ = b1.await;
            let _ = b2.await;
        });
        let peak = flystem_rt_active_threads();
        assert!(peak >= 3, "expected worker + blocking threads >= 3, got {peak}");

        // 等待 blocking 线程空闲回收（keep_alive_secs = 1）
        std::thread::sleep(std::time::Duration::from_millis(1400));
        let after_reclaim = flystem_rt_active_threads();
        assert!(
            after_reclaim < peak,
            "expected blocking threads reclaimed: peak={peak}, after={after_reclaim}"
        );

        // 关闭 Runtime，所有线程应归零
        flystem_rt_shutdown(2000);
        assert_eq!(flystem_rt_active_threads(), 0);

        let recorded = history.lock().unwrap().clone();
        assert!(recorded.contains(&peak));
        assert_eq!(recorded.last().copied(), Some(0));
    }

    fn sample_user_id() -> UserId {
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
    fn ffi_auth_context_enforces_rbac_and_actor_fallback() {
        let uid = sample_user_id();

        // 1. auth_required = false -> 匿名放行
        let anon_req = FfiRequest {
            entity: "book".into(),
            action: "list".into(),
            actor_id: None,
            auth: Some(FfiAuthContext::default()),
            payload: serde_json::json!({}),
        };
        assert!(anon_req.require_permission("demo:book:read").is_ok());

        // 2. auth_required = true 且无 user_id -> UNAUTHORIZED
        let unauth_req = FfiRequest {
            entity: "book".into(),
            action: "list".into(),
            actor_id: None,
            auth: Some(FfiAuthContext {
                auth_required: true,
                ..Default::default()
            }),
            payload: serde_json::json!({}),
        };
        assert_eq!(
            unauth_req.require_permission("demo:book:read").unwrap_err().code(),
            "UNAUTHORIZED"
        );

        // 3. 仅有 demo:book:read -> 读放行、写 FORBIDDEN，且 effective_actor_id 回退至 auth.user_id
        let reader_req = FfiRequest {
            entity: "book".into(),
            action: "create".into(),
            actor_id: None,
            auth: Some(FfiAuthContext {
                auth_required: true,
                user_id: Some(uid.clone()),
                permissions: vec!["demo:book:read".into()],
                ..Default::default()
            }),
            payload: serde_json::json!({}),
        };
        assert_eq!(reader_req.effective_actor_id(), Some(uid.clone()));
        assert!(reader_req.require_permission("demo:book:read").is_ok());
        assert_eq!(
            reader_req.require_permission("demo:book:write").unwrap_err().code(),
            "FORBIDDEN"
        );

        // 4. 前缀通配 demo:book:* 与 is_admin 均放行（含 JSON 字符串反序列化验证）
        let raw_json = serde_json::json!({
            "entity": "book",
            "action": "delete",
            "auth": {
                "auth_required": true,
                "user_id": uid.to_string(),
                "username": "alice",
                "permissions": ["demo:book:*"]
            },
            "payload": {}
        });
        let wildcard_req: FfiRequest = serde_json::from_value(raw_json).unwrap();
        assert_eq!(wildcard_req.effective_actor_id(), Some(uid.clone()));
        assert!(wildcard_req.require_permission("demo:book:write").is_ok());
        assert!(!wildcard_req.is_admin());

        let admin_req = FfiRequest {
            entity: "book".into(),
            action: "delete".into(),
            actor_id: None,
            auth: Some(FfiAuthContext {
                auth_required: true,
                user_id: Some(uid),
                is_admin: true,
                ..Default::default()
            }),
            payload: serde_json::json!({}),
        };
        assert!(admin_req.is_admin());
        assert!(admin_req.require_permission("any:perm:write").is_ok());
    }
}
