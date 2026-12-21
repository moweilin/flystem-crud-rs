pub mod entity;
pub mod service;
#[allow(dead_code, unused_imports)]
pub mod crud {
    include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs"));
}

use std::ffi::{c_char, c_void};

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use flystem_example_catalog::crud::book::service::{self as book_service, CreateDto as BookCreateDto};
use flystem_ffi::{FfiAuthContext, FfiRequest, FreeCallback, SqlCallback};
use flystem_seaorm_core::crud::{CrudError, PageSpec};
use sea_orm::DatabaseConnection;
use serde::Deserialize;
use uuid::Uuid;

use crate::crud::reading_note::service::{
    self as note_service, CreateDto as NoteCreateDto,
};
use crate::service::BatchTxRequest;

// 通道 B：导出 Java 托管 Tokio Runtime 生命周期与动态线程配额同步 C ABI
pub use flystem_ffi::{flystem_rt_active_threads, flystem_rt_init, flystem_rt_shutdown};

#[derive(Deserialize)]
struct PageParams {
    #[serde(default = "default_page")]
    page: u64,
    #[serde(default = "default_page_size")]
    page_size: u64,
}

fn default_page() -> u64 {
    1
}
fn default_page_size() -> u64 {
    20
}

/// 进程内 Axum Router（薄 HTTP 适配层：不写业务逻辑，全部直接委托给 Rust `service` 层）。
fn build_router(db: DatabaseConnection) -> Router {
    Router::new()
        .route("/api/rust/ping", get(handle_ping))
        .route("/api/_meta", get(handle_meta))
        .route("/api/book", get(handle_list_books).post(handle_create_book))
        .route("/api/book/batch-tx", post(handle_batch_tx))
        .route(
            "/api/book/{id}",
            get(handle_get_book).delete(handle_delete_book),
        )
        .route(
            "/api/reading_note",
            get(handle_list_notes).post(handle_create_note),
        )
        .route(
            "/api/reading_note/{id}",
            get(handle_get_note).delete(handle_delete_note),
        )
        .with_state(db)
}

async fn handle_ping(Extension(auth): Extension<FfiAuthContext>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "ok": true,
        "engine": "axum-over-ffi",
        "user_id": auth.user_id,
        "username": auth.username,
        "roles": auth.roles,
        "is_admin": auth.is_admin,
    }))
}

async fn handle_meta(Extension(auth): Extension<FfiAuthContext>) -> Json<serde_json::Value> {
    let is_admin = auth.is_admin || auth.roles.iter().any(|r| r == "admin");
    let mut items = flystem_example_catalog::crud::ffi::meta_items(is_admin);
    items.extend(crud::ffi::meta_items(is_admin));
    Json(serde_json::to_value(items).unwrap())
}

async fn handle_list_books(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Query(q): Query<PageParams>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:book:read") {
        return err_resp(e);
    }
    match book_service::list_page(&db, PageSpec::new(q.page, q.page_size)).await {
        Ok(res) => (StatusCode::OK, Json(serde_json::to_value(res).unwrap())),
        Err(e) => err_resp(e),
    }
}

async fn handle_create_book(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Json(dto): Json<BookCreateDto>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:book:write") {
        return err_resp(e);
    }
    match book_service::create(&db, dto, auth.user_id.clone()).await {
        Ok(created) => (StatusCode::CREATED, Json(serde_json::to_value(created).unwrap())),
        Err(e) => err_resp(e),
    }
}

async fn handle_get_book(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Path(id): Path<Uuid>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:book:read") {
        return err_resp(e);
    }
    match book_service::get(&db, id).await {
        Ok(model) => (StatusCode::OK, Json(serde_json::to_value(model).unwrap())),
        Err(e) => err_resp(e),
    }
}

async fn handle_delete_book(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Path(id): Path<Uuid>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:book:write") {
        return err_resp(e);
    }
    match book_service::delete(&db, id, auth.user_id.clone()).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

async fn handle_batch_tx(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Json(req): Json<BatchTxRequest>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:book:write") {
        return err_resp(e);
    }
    match service::batch_tx(&db, req, auth.user_id.clone()).await {
        Ok(res) if res.rolled_back => {
            (StatusCode::CONFLICT, Json(serde_json::to_value(res).unwrap()))
        }
        Ok(res) => (StatusCode::CREATED, Json(serde_json::to_value(res).unwrap())),
        Err(e) => err_resp(e),
    }
}

async fn handle_list_notes(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Query(q): Query<PageParams>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:reading_note:read") {
        return err_resp(e);
    }
    match note_service::list_page(&db, PageSpec::new(q.page, q.page_size)).await {
        Ok(res) => (StatusCode::OK, Json(serde_json::to_value(res).unwrap())),
        Err(e) => err_resp(e),
    }
}

async fn handle_create_note(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Json(dto): Json<NoteCreateDto>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:reading_note:write") {
        return err_resp(e);
    }
    match note_service::create(&db, dto, auth.user_id.clone()).await {
        Ok(created) => (StatusCode::CREATED, Json(serde_json::to_value(created).unwrap())),
        Err(e) => err_resp(e),
    }
}

async fn handle_get_note(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Path(id): Path<Uuid>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:reading_note:read") {
        return err_resp(e);
    }
    match note_service::get(&db, id).await {
        Ok(model) => (StatusCode::OK, Json(serde_json::to_value(model).unwrap())),
        Err(e) => err_resp(e),
    }
}

async fn handle_delete_note(
    State(db): State<DatabaseConnection>,
    Extension(auth): Extension<FfiAuthContext>,
    Path(id): Path<Uuid>,
) -> (StatusCode, Json<serde_json::Value>) {
    if let Err(e) = auth.require_permission("demo:reading_note:write") {
        return err_resp(e);
    }
    match note_service::delete(&db, id, auth.user_id.clone()).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))),
        Err(e) => err_resp(e),
    }
}

fn err_resp(err: CrudError) -> (StatusCode, Json<serde_json::Value>) {
    let status = match &err {
        CrudError::BadRequest(_) => StatusCode::BAD_REQUEST,
        CrudError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
        CrudError::Forbidden(_) => StatusCode::FORBIDDEN,
        CrudError::NotFound(_) => StatusCode::NOT_FOUND,
        CrudError::Conflict(_) => StatusCode::CONFLICT,
        CrudError::Db(_) | CrudError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (
        status,
        Json(serde_json::json!({
            "code": err.code(),
            "message": err.to_string(),
        })),
    )
}

/// 聚合分发：合并共享领域库 `catalog`（`book`）与本 crate 专属实体（`reading_note`）及自定义 `#[flystem_ffi]` 服务方法（`batch_tx`）。
async fn aggregate_dispatch(
    db: &DatabaseConnection,
    req: FfiRequest,
) -> Result<serde_json::Value, CrudError> {
    match (req.entity.as_str(), req.action.as_str()) {
        ("*", "sync_schema") | ("_schema", "sync") => {
            flystem_example_catalog::crud::ffi::sync_schema(db).await?;
            crud::ffi::sync_schema(db).await?;
            Ok(serde_json::json!({ "ok": true }))
        }
        ("*", "meta") | ("_meta", "meta") | ("_meta", "list") => {
            let is_admin = req.is_admin();
            let mut items = flystem_example_catalog::crud::ffi::meta_items(is_admin);
            items.extend(crud::ffi::meta_items(is_admin));
            serde_json::to_value(items).map_err(|e| CrudError::internal(e.to_string()))
        }
        ("book", "batch_tx") => crud::ffi::dispatch(db, req).await,
        ("book", _) => flystem_example_catalog::crud::ffi::dispatch(db, req).await,
        ("reading_note", _) => crud::ffi::dispatch(db, req).await,
        (entity, action) => Err(CrudError::bad_request(format!(
            "未知的 CRUD 操作: {entity}.{action}"
        ))),
    }
}

/// 通道 1（HTTP 直通）：进程内 Axum Router-over-FFI（不包 Spring 事务，由 SeaORM 自行管理事务）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flystem_http_call(
    backend: *const c_char,
    req_json: *const c_char,
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: *mut c_void,
) -> *mut c_char {
    unsafe { flystem_ffi::execute_http_call(backend, req_json, sql_cb, free_cb, ctx, build_router) }
}

/// 通道 2（Service Client）：Java 内部 `*Client` 直达 Rust `service` 层（天然支持参与 Java `@Transactional`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn flystem_crud_call(
    backend: *const c_char,
    req_json: *const c_char,
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: *mut c_void,
) -> *mut c_char {
    unsafe {
        flystem_ffi::execute_ffi_call(
            backend,
            req_json,
            sql_cb,
            free_cb,
            ctx,
            |db, req| async move { aggregate_dispatch(&db, req).await },
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flystem_crud_free(ptr: *mut c_char) {
    unsafe {
        flystem_ffi::free_c_string(ptr);
    }
}
