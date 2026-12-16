//! 基于 SeaORM `ProxyDatabaseTrait` 的 Java JDBC 回调数据库代理。

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Arc;

use flystem_seaorm_core::crud::CrudError;
use sea_orm::{
    Database, DatabaseBackend, DatabaseConnection, DbErr, ProxyDatabaseTrait, ProxyExecResult,
    ProxyRow, Statement,
};

use crate::protocol::{SqlProxyRequest, SqlProxyResponse, TypedValue};

/// Java 侧提供的 SQL 执行回调：接收 `(ctx, req_json)`，返回 NUL 结尾 UTF-8 JSON 响应指针。
pub type SqlCallback = unsafe extern "C" fn(ctx: *mut c_void, req_json: *const c_char) -> *mut c_char;

/// Java 侧提供的响应指针释放回调（若为 `None` 则表示由调用方 Arena 托管无需显式释放）。
pub type FreeCallback = Option<unsafe extern "C" fn(ptr: *mut c_char)>;

/// 将 C 回调封装为 SeaORM `ProxyDatabaseTrait`。
///
/// 配合同线程 `current_thread` 执行器使用时，所有回调均在调用方 Java 线程同步执行，
/// 天然兼容 Spring `@Transactional` / `ThreadLocal` 连接管理。
pub struct JdbcProxyDatabase {
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: usize,
}

// `ctx` 仅在同线程回调中透传给 Java 侧，不跨线程转移。
unsafe impl Send for JdbcProxyDatabase {}
unsafe impl Sync for JdbcProxyDatabase {}

impl std::fmt::Debug for JdbcProxyDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JdbcProxyDatabase")
            .field("ctx", &self.ctx)
            .finish()
    }
}

impl JdbcProxyDatabase {
    pub fn new(sql_cb: SqlCallback, free_cb: FreeCallback, ctx: *mut c_void) -> Self {
        Self {
            sql_cb,
            free_cb,
            ctx: ctx as usize,
        }
    }

    fn invoke(&self, req: &SqlProxyRequest) -> Result<SqlProxyResponse, DbErr> {
        let req_json = serde_json::to_string(req)
            .map_err(|e| DbErr::Custom(format!("serialize SqlProxyRequest failed: {e}")))?;
        let c_req = CString::new(req_json)
            .map_err(|e| DbErr::Custom(format!("SqlProxyRequest contains NUL byte: {e}")))?;

        let raw_resp = unsafe { (self.sql_cb)(self.ctx as *mut c_void, c_req.as_ptr()) };
        if raw_resp.is_null() {
            return Err(DbErr::Custom("Java SQL callback returned null pointer".into()));
        }

        let resp_str = unsafe { CStr::from_ptr(raw_resp) }
            .to_str()
            .map(|s| s.to_owned())
            .map_err(|e| DbErr::Custom(format!("Java SQL callback returned invalid UTF-8: {e}")));

        if let Some(free_fn) = self.free_cb {
            unsafe { free_fn(raw_resp) };
        }

        let resp_str = resp_str?;
        let parsed: SqlProxyResponse = serde_json::from_str(&resp_str)
            .map_err(|e| DbErr::Custom(format!("invalid SqlProxyResponse JSON: {e}")))?;
        if !parsed.ok {
            return Err(DbErr::Custom(
                parsed
                    .error
                    .unwrap_or_else(|| "unknown JDBC proxy error".into()),
            ));
        }
        Ok(parsed)
    }
}

#[sea_orm::prelude::async_trait::async_trait]
impl ProxyDatabaseTrait for JdbcProxyDatabase {
    async fn query(&self, statement: Statement) -> Result<Vec<ProxyRow>, DbErr> {
        let values = statement
            .values
            .as_ref()
            .map(|vals| vals.0.iter().map(TypedValue::from_sea_value).collect())
            .unwrap_or_default();
        let req = SqlProxyRequest {
            op: "query".into(),
            sql: statement.sql,
            values,
        };
        let resp = self.invoke(&req)?;
        let raw_rows = resp.rows.unwrap_or_default();
        let mut out = Vec::with_capacity(raw_rows.len());
        for row_map in raw_rows {
            let mut values_map = BTreeMap::new();
            for (col, typed_val) in row_map {
                let sea_val = typed_val.into_sea_value().map_err(DbErr::Custom)?;
                values_map.insert(col, sea_val);
            }
            out.push(ProxyRow { values: values_map });
        }
        Ok(out)
    }

    async fn execute(&self, statement: Statement) -> Result<ProxyExecResult, DbErr> {
        let values = statement
            .values
            .as_ref()
            .map(|vals| vals.0.iter().map(TypedValue::from_sea_value).collect())
            .unwrap_or_default();
        let req = SqlProxyRequest {
            op: "execute".into(),
            sql: statement.sql,
            values,
        };
        let resp = self.invoke(&req)?;
        Ok(ProxyExecResult {
            last_insert_id: resp.last_insert_id.unwrap_or(0),
            rows_affected: resp.rows_affected.unwrap_or(0),
        })
    }

    async fn ping(&self) -> Result<(), DbErr> {
        let req = SqlProxyRequest {
            op: "ping".into(),
            sql: String::new(),
            values: Vec::new(),
        };
        let _ = self.invoke(&req)?;
        Ok(())
    }

    async fn begin(&self) {
        let req = SqlProxyRequest {
            op: "begin".into(),
            sql: String::new(),
            values: Vec::new(),
        };
        let _ = self.invoke(&req);
    }

    async fn commit(&self) {
        let req = SqlProxyRequest {
            op: "commit".into(),
            sql: String::new(),
            values: Vec::new(),
        };
        let _ = self.invoke(&req);
    }

    async fn rollback(&self) {
        let req = SqlProxyRequest {
            op: "rollback".into(),
            sql: String::new(),
            values: Vec::new(),
        };
        let _ = self.invoke(&req);
    }
}

/// 按数据库方言名称构造 `DatabaseConnection`（`"postgres"` | `"mysql"` | `"sqlite"`）。
pub async fn connect_jdbc_proxy(
    backend: &str,
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: *mut c_void,
) -> Result<DatabaseConnection, CrudError> {
    let db_backend = parse_backend(backend)?;
    let proxy: Arc<Box<dyn ProxyDatabaseTrait>> =
        Arc::new(Box::new(JdbcProxyDatabase::new(sql_cb, free_cb, ctx)));
    Ok(Database::connect_proxy(db_backend, proxy).await?)
}

/// 解析方言标识。
pub fn parse_backend(backend: &str) -> Result<DatabaseBackend, CrudError> {
    match backend.trim().to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" | "pg" => Ok(DatabaseBackend::Postgres),
        "mysql" | "mariadb" => Ok(DatabaseBackend::MySql),
        "sqlite" | "sqlite3" => Ok(DatabaseBackend::Sqlite),
        other => Err(CrudError::bad_request(format!(
            "不支持的数据库方言 `{other}`（可选：postgres | mysql | sqlite）"
        ))),
    }
}
