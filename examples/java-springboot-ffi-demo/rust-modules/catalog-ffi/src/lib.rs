pub mod service;
#[allow(dead_code, unused_imports)]
pub mod crud {
    include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs"));
}

use std::ffi::{c_char, c_void};

use flystem_example_catalog::crud::book::service::{self as book_service, CreateDto as BookCreateDto};
use flystem_native_host::axum::extract::{Extension, Path, Query, State};
use flystem_native_host::axum::http::StatusCode;
use flystem_native_host::axum::routing::{get, post};
use flystem_native_host::axum::{Json, Router};
use flystem_native_host::flystem_ffi::{FfiAuthContext, FfiRequest, FreeCallback, SqlCallback};
use flystem_native_host::flystem_seaorm_core::crud::{CrudError, PageSpec};
use flystem_native_host::sea_orm::DatabaseConnection;
use flystem_native_host::serde::Deserialize;
use flystem_native_host::serde_json;
use flystem_native_host::uuid::Uuid;

use crate::service::BatchTxRequest;

// 导出插件编译期 ABI 指纹（由 Java FlystemFfiHostManager 启动期与宿主强制比对）
flystem_native_host::export_module_abi!();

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
        .with_state(db)
}

async fn handle_ping(Extension(auth): Extension<FfiAuthContext>) -> Json<serde_json::Value> {
    let shared_tokio_active = flystem_native_host::flystem_ffi::runtime_handle().is_some();
    Json(serde_json::json!({
        "ok": true,
        "engine": "axum-over-ffi",
        "module": "flystem_catalog_ffi",
        "shared_tokio_active": shared_tokio_active,
        "user_id": auth.user_id,
        "username": auth.username,
        "roles": auth.roles,
        "is_admin": auth.is_admin,
    }))
}

async fn handle_meta(Extension(auth): Extension<FfiAuthContext>) -> Json<serde_json::Value> {
    let is_admin = auth.is_admin || auth.roles.iter().any(|r| r == "admin");
    let items = flystem_example_catalog::crud::ffi::meta_items(is_admin);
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

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flystem_http_call(
    backend: *const c_char,
    req_json: *const c_char,
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: *mut c_void,
) -> *mut c_char {
    unsafe {
        flystem_native_host::flystem_ffi::execute_http_call(
            backend,
            req_json,
            sql_cb,
            free_cb,
            ctx,
            build_router,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flystem_crud_call(
    backend: *const c_char,
    req_json: *const c_char,
    sql_cb: SqlCallback,
    free_cb: FreeCallback,
    ctx: *mut c_void,
) -> *mut c_char {
    unsafe {
        flystem_native_host::flystem_ffi::execute_ffi_call(
            backend,
            req_json,
            sql_cb,
            free_cb,
            ctx,
            |db, req: FfiRequest| async move {
                match (req.entity.as_str(), req.action.as_str()) {
                    ("*", "sync_schema") | ("_schema", "sync") => {
                        flystem_example_catalog::crud::ffi::sync_schema(&db).await?;
                        Ok(serde_json::json!({ "ok": true }))
                    }
                    ("*", "meta") | ("_meta", "meta") | ("_meta", "list") => {
                        let items = flystem_example_catalog::crud::ffi::meta_items(req.is_admin());
                        serde_json::to_value(items).map_err(|e| CrudError::internal(e.to_string()))
                    }
                    ("book", "batch_tx") => crud::ffi::dispatch(&db, req).await,
                    ("book", _) => flystem_example_catalog::crud::ffi::dispatch(&db, req).await,
                    (entity, action) => Err(CrudError::bad_request(format!(
                        "未知的 catalog 操作: {entity}.{action}"
                    ))),
                }
            },
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flystem_crud_free(ptr: *mut c_char) {
    unsafe {
        flystem_native_host::free_c_string(ptr);
    }
}
