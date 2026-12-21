//! 通道 B：由 Java 托管生命周期的 Tokio 多线程 Runtime 与跨语言动态线程配额同步。
//!
//! 设计原则：
//! 1. **惰性按需启动**：不调用 [`flystem_rt_init`] 时不创建任何 Tokio 线程（通道 A 零开销）；
//! 2. **实时线程配额回同步**：通过 Tokio 原生 `on_thread_start` / `on_thread_stop` 维护精确的活跃 OS
//!    线程计数，并在每次创建或空闲回收（`thread_keep_alive`）时回调 Java，驱动 Java `ThreadPoolExecutor`
//!    动态缩放（如总限额 200 → Rust 占 10 时 Java 为 190 → Rust 回收到 8 时 Java 升为 192）；
//! 3. **SQL 仍强制走 `ProxyDatabase`**：即使在通道 B 的异步任务中，所有 SeaORM 数据库访问仍只通过
//!    [`crate::proxy::connect_jdbc_proxy`] 回调 Java JDBC 提交，不引入任何原生 `sqlx` 驱动或连接池。

use std::ffi::c_void;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::sync::Arc;
use std::time::Duration;

use flystem_seaorm_core::crud::CrudError;
use sea_orm::{Database, DatabaseConnection, ProxyDatabaseTrait};
use tokio::runtime::{Builder, Handle, Runtime};

use crate::proxy::{FreeCallback, JdbcProxyDatabase, SqlCallback, parse_backend};

/// Rust → Java 线程数变更回调：每次 Tokio worker/blocking 线程启动或回收退出时触发，
/// 传入当前 Rust Tokio 实际存活线程总数 `active_threads`。
pub type ThreadCountCallback = unsafe extern "C" fn(ctx: *mut c_void, active_threads: usize);

/// Tokio Runtime 初始化参数（通常由 Java Spring 配置注入）。
#[derive(Debug, Clone, Copy)]
pub struct RuntimeConfig {
    /// 常驻 worker 线程数（建议 2~4；传 0 时自动取 `min(cpu/2, 4).max(2)`）
    pub worker_threads: usize,
    /// `spawn_blocking` 最大线程上限（传 0 时默认 32）
    pub max_blocking_threads: usize,
    /// 空闲 blocking 线程自动回收时间（秒；传 0 时默认 15s）
    pub keep_alive_secs: u64,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Self {
            worker_threads: (cpus / 2).clamp(2, 4),
            max_blocking_threads: 32,
            keep_alive_secs: 15,
        }
    }
}

struct ManagedRuntime {
    rt: Runtime,
}

static RUNTIME_SLOT: OnceLock<Mutex<Option<ManagedRuntime>>> = OnceLock::new();
static ACTIVE_THREADS: AtomicUsize = AtomicUsize::new(0);

fn slot() -> &'static Mutex<Option<ManagedRuntime>> {
    RUNTIME_SLOT.get_or_init(|| Mutex::new(None))
}

/// 初始化全局托管 Tokio Runtime，并注册线程创建/回收回调以与 Java 共享线程总限额。
///
/// 若 Runtime 已存在则先返回 `Ok(())`（幂等）；如需重建请先调用 [`shutdown_runtime`]。
///
/// # Safety
/// 若 `cb` 为 `Some`，调用方须保证在 [`shutdown_runtime`] 完成前回调函数指针与 `ctx` 持续有效且线程安全。
pub unsafe fn init_runtime(
    cfg: RuntimeConfig,
    cb: Option<ThreadCountCallback>,
    ctx: *mut c_void,
) -> Result<(), String> {
    let mut guard = slot()
        .lock()
        .map_err(|_| "runtime mutex poisoned".to_string())?;
    if guard.is_some() {
        return Ok(());
    }

    let defaults = RuntimeConfig::default();
    let workers = if cfg.worker_threads == 0 {
        defaults.worker_threads
    } else {
        cfg.worker_threads
    };
    let max_blocking = if cfg.max_blocking_threads == 0 {
        defaults.max_blocking_threads
    } else {
        cfg.max_blocking_threads
    };
    let keep_alive = if cfg.keep_alive_secs == 0 {
        defaults.keep_alive_secs
    } else {
        cfg.keep_alive_secs
    };

    let ctx_addr = ctx as usize;
    let mut builder = Builder::new_multi_thread();
    builder
        .worker_threads(workers)
        .max_blocking_threads(max_blocking)
        .thread_keep_alive(Duration::from_secs(keep_alive))
        .thread_name("flystem-tokio")
        .enable_all();

    builder.on_thread_start(move || {
        let cur = ACTIVE_THREADS.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(f) = cb {
            unsafe { f(ctx_addr as *mut c_void, cur) };
        }
    });

    builder.on_thread_stop(move || {
        let prev = ACTIVE_THREADS.fetch_sub(1, Ordering::SeqCst);
        let cur = prev.saturating_sub(1);
        if let Some(f) = cb {
            unsafe { f(ctx_addr as *mut c_void, cur) };
        }
    });

    let rt = builder
        .build()
        .map_err(|e| format!("failed to build managed tokio runtime: {e}"))?;

    *guard = Some(ManagedRuntime { rt });
    Ok(())
}

/// 返回当前 Tokio Runtime 实际存活的 OS 线程数（worker + blocking）。
pub fn active_thread_count() -> usize {
    ACTIVE_THREADS.load(Ordering::SeqCst)
}

/// 获取已初始化的托管 Tokio Runtime Handle（未初始化时返回 `None`）。
pub fn runtime_handle() -> Option<Handle> {
    let guard = slot().lock().ok()?;
    guard.as_ref().map(|m| m.rt.handle().clone())
}

/// 在通道 B 的托管 Tokio Runtime 上执行异步任务，同时强制通过 `ProxyDatabase` 回调 Java JDBC。
pub fn spawn_proxy_task<F, Fut>(
    backend: String,
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: *mut c_void,
    task: F,
) -> Result<tokio::task::JoinHandle<Result<serde_json::Value, CrudError>>, CrudError>
where
    F: FnOnce(DatabaseConnection) -> Fut + Send + 'static,
    Fut: Future<Output = Result<serde_json::Value, CrudError>> + Send + 'static,
{
    let handle = runtime_handle().ok_or_else(|| {
        CrudError::internal("托管 Tokio Runtime 尚未初始化，请先由 Java 侧调用 flystem_rt_init")
    })?;
    let db_backend = parse_backend(&backend)?;
    let proxy: Arc<Box<dyn ProxyDatabaseTrait>> =
        Arc::new(Box::new(JdbcProxyDatabase::new(sql_cb, free_cb, ctx)));
    Ok(handle.spawn(async move {
        let db = Database::connect_proxy(db_backend, proxy).await?;
        task(db).await
    }))
}

/// 优雅关闭托管 Tokio Runtime，所有 worker / blocking 线程退出并触发 `on_thread_stop` 将配额归还 Java。
pub fn shutdown_runtime(timeout_ms: u64) {
    let taken = {
        let Ok(mut guard) = slot().lock() else {
            return;
        };
        guard.take()
    };
    if let Some(managed) = taken {
        managed
            .rt
            .shutdown_timeout(Duration::from_millis(timeout_ms.max(100)));
    }
}

/// C ABI：初始化 Java 托管的 Tokio Runtime。成功返回 `0`，失败返回 `-1`。
///
/// # Safety
/// 若 `thread_count_cb` 非空，须保证其在 [`flystem_rt_shutdown`] 完成前保持有效且线程安全。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flystem_rt_init(
    worker_threads: u32,
    max_blocking_threads: u32,
    keep_alive_secs: u64,
    thread_count_cb: Option<ThreadCountCallback>,
    ctx: *mut c_void,
) -> i32 {
    let cfg = RuntimeConfig {
        worker_threads: worker_threads as usize,
        max_blocking_threads: max_blocking_threads as usize,
        keep_alive_secs,
    };
    match unsafe { init_runtime(cfg, thread_count_cb, ctx) } {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

/// C ABI：查询当前 Tokio Runtime 存活线程数（worker + blocking）。
#[unsafe(no_mangle)]
pub extern "C" fn flystem_rt_active_threads() -> usize {
    active_thread_count()
}

/// C ABI：优雅关闭托管 Tokio Runtime，归还全部线程配额。
#[unsafe(no_mangle)]
pub extern "C" fn flystem_rt_shutdown(timeout_ms: u64) {
    shutdown_runtime(timeout_ms);
}
