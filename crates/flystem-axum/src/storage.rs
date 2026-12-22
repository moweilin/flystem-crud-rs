//! Axum 文件存储路由（推荐挂载在 `/api/files`）。

use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use bytes::Bytes;
use flystem_seaorm_core::crud::{PageSpec, PagedList};
use flystem_storage::{
    entity::file, FileQuery, FileRefTarget, GcReport, RetentionPolicy, StorageService, UploadInput,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::{extract_bearer_token, CurrentUser, HasAuthState};
use crate::error::ApiError;
use crate::pagination::PageQuery;

crate::register_permissions! {
    "sys:file:read"   => ("sys", "查看与下载文件"),
    "sys:file:upload" => ("sys", "上传文件"),
    "sys:file:delete" => ("sys", "删除文件与执行存储清理"),
}

/// 业务 `AppState` 实现此 trait 后即可直接挂载 [`router`]。
pub trait HasStorageState: HasAuthState {
    fn storage_service(&self) -> StorageService;
}

/// 开箱即用的文件存储路由，建议在业务侧 `.nest("/api/files", flystem_axum::storage::router())`。
pub fn router<S>() -> Router<S>
where
    S: HasStorageState + Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/", get(handle_list::<S>))
        .route("/upload", post(handle_upload::<S>))
        .route("/gc", post(handle_gc::<S>))
        .route("/{id}/download", get(handle_download::<S>))
        .route("/{id}/presign", get(handle_presign::<S>))
        .route("/{id}/retention", put(handle_set_retention::<S>))
        .route("/{id}", delete(handle_delete::<S>))
}

#[derive(Deserialize)]
struct ListFilesParams {
    #[serde(flatten)]
    page: PageQuery,
    #[serde(flatten)]
    filter: FileQuery,
}

async fn handle_list<S: HasStorageState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(params): Query<ListFilesParams>,
) -> Result<crate::ApiResponse<PagedList<file::Model>>, ApiError> {
    user.require_permission("sys:file:read")?;
    let svc = state.storage_service();
    let res = svc
        .list_files(
            params.filter,
            PageSpec::new(params.page.page, params.page.page_size),
        )
        .await?;
    Ok(crate::ApiResponse::ok(res))
}

async fn handle_upload<S: HasStorageState>(
    State(state): State<S>,
    user: CurrentUser,
    mut multipart: Multipart,
) -> Result<crate::ApiResponse<file::Model>, ApiError> {
    user.require_permission("sys:file:upload")?;

    let mut filename = String::from("upload.bin");
    let mut content_type = String::from("application/octet-stream");
    let mut file_bytes: Option<Bytes> = None;
    let mut is_public = false;
    let mut retention = RetentionPolicy::AutoGc;
    let mut biz_type: Option<String> = None;
    let mut biz_id: Option<String> = None;
    let mut field_name = String::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("解析 multipart 失败: {e}")))?
    {
        let name = field.name().unwrap_or_default().to_string();
        match name.as_str() {
            "file" => {
                if let Some(fname) = field.file_name() {
                    if !fname.trim().is_empty() {
                        filename = fname.to_string();
                    }
                }
                if let Some(ct) = field.content_type() {
                    if !ct.trim().is_empty() {
                        content_type = ct.to_string();
                    }
                }
                file_bytes = Some(
                    field
                        .bytes()
                        .await
                        .map_err(|e| ApiError::bad_request(format!("读取文件流失败: {e}")))?,
                );
            }
            "is_public" => {
                if let Ok(v) = field.text().await {
                    is_public = matches!(v.trim(), "1" | "true" | "TRUE");
                }
            }
            "retention" => {
                if let Ok(v) = field.text().await {
                    if let Some(r) = RetentionPolicy::parse(&v) {
                        retention = r;
                    }
                }
            }
            "biz_type" => {
                if let Ok(v) = field.text().await {
                    if !v.trim().is_empty() {
                        biz_type = Some(v.trim().to_string());
                    }
                }
            }
            "biz_id" => {
                if let Ok(v) = field.text().await {
                    if !v.trim().is_empty() {
                        biz_id = Some(v.trim().to_string());
                    }
                }
            }
            "field_name" => {
                if let Ok(v) = field.text().await {
                    field_name = v.trim().to_string();
                }
            }
            _ => {}
        }
    }

    let data = file_bytes.ok_or_else(|| ApiError::bad_request("缺少 `file` 表单字段"))?;
    let bind = match (biz_type, biz_id) {
        (Some(bt), Some(bid)) => Some(FileRefTarget::new(bt, bid, field_name)),
        _ => None,
    };

    let svc = state.storage_service();
    let saved = svc
        .upload(UploadInput {
            filename,
            content_type,
            data,
            is_public,
            retention,
            bind,
            actor_id: Some(user.0.user.id),
        })
        .await?;
    Ok(crate::ApiResponse::created(saved))
}

async fn handle_download<S: HasStorageState>(
    State(state): State<S>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let svc = state.storage_service();
    let meta = svc.get_file(id).await?;
    if !meta.is_public {
        let auth = state.auth_state();
        let token = extract_bearer_token(&headers)
            .ok_or_else(|| ApiError::unauthorized("私有文件需要 Bearer 认证"))?;
        let user = flystem_auth::service::authenticate_token(&auth.db, &auth.policy, token)
            .await?
            .ok_or_else(|| ApiError::unauthorized("登录会话无效或已过期"))?;
        if !user.has_permission("sys:file:read") {
            return Err(ApiError::forbidden("缺少权限 `sys:file:read`"));
        }
    }
    let (meta, bytes) = svc.download(id).await?;
    let mut resp = bytes.into_response();
    if let Ok(ct) = meta.content_type.parse() {
        resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    Ok(resp)
}

#[derive(Deserialize)]
struct PresignParams {
    ttl_secs: Option<u64>,
}

async fn handle_presign<S: HasStorageState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Query(q): Query<PresignParams>,
) -> Result<crate::ApiResponse<serde_json::Value>, ApiError> {
    user.require_permission("sys:file:read")?;
    let svc = state.storage_service();
    let url = svc.presign_get_url(id, q.ttl_secs.unwrap_or(900)).await?;
    Ok(crate::ApiResponse::ok(serde_json::json!({ "url": url })))
}

#[derive(Deserialize)]
struct SetRetentionRequest {
    retention: RetentionPolicy,
}

async fn handle_set_retention<S: HasStorageState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(req): Json<SetRetentionRequest>,
) -> Result<crate::ApiResponse<file::Model>, ApiError> {
    user.require_permission("sys:file:delete")?;
    let svc = state.storage_service();
    let updated = svc
        .set_retention(id, req.retention, Some(user.0.user.id))
        .await?;
    Ok(crate::ApiResponse::ok(updated))
}

#[derive(Deserialize, Default)]
struct GcParams {
    grace_secs: Option<i64>,
    batch_size: Option<u64>,
}

async fn handle_gc<S: HasStorageState>(
    State(state): State<S>,
    user: CurrentUser,
    Query(q): Query<GcParams>,
) -> Result<crate::ApiResponse<GcReport>, ApiError> {
    user.require_permission("sys:file:delete")?;
    let svc = state.storage_service();
    let cfg = svc.config();
    let report = svc
        .gc_unreferenced(
            q.grace_secs.unwrap_or(cfg.orphan_grace_secs),
            q.batch_size.unwrap_or(cfg.gc_batch_size),
        )
        .await?;
    Ok(crate::ApiResponse::ok(report))
}

async fn handle_delete<S: HasStorageState>(
    State(state): State<S>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<crate::EmptyResponse, ApiError> {
    user.require_permission("sys:file:delete")?;
    let svc = state.storage_service();
    svc.soft_delete(id, Some(user.0.user.id)).await?;
    Ok(crate::ApiResponse::empty())
}

#[cfg(feature = "openapi")]
mod storage_openapi {
    use utoipa::OpenApi;

    #[utoipa::path(get, path = "/", tag = "storage", description = "所需权限: `sys:file:read`", security(("bearer_auth" = [])), responses((status = 200, description = "分页查询文件列表")))]
    #[allow(dead_code)]
    fn list_files_stub() {}
    #[utoipa::path(post, path = "/upload", tag = "storage", description = "所需权限: `sys:file:upload`", security(("bearer_auth" = [])), responses((status = 201, description = "上传文件（multipart/form-data）")))]
    #[allow(dead_code)]
    fn upload_file_stub() {}
    #[utoipa::path(post, path = "/gc", tag = "storage", description = "所需权限: `sys:file:delete`", security(("bearer_auth" = [])), responses((status = 200, description = "回收无引用孤儿文件")))]
    #[allow(dead_code)]
    fn gc_files_stub() {}
    #[utoipa::path(get, path = "/{id}/download", tag = "storage", description = "所需权限: `sys:file:read`（私有文件）", security(("bearer_auth" = [])), params(("id" = String, Path, description = "文件 ID")), responses((status = 200, description = "下载文件内容")))]
    #[allow(dead_code)]
    fn download_file_stub() {}
    #[utoipa::path(get, path = "/{id}/presign", tag = "storage", description = "所需权限: `sys:file:read`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "文件 ID")), responses((status = 200, description = "生成临时预签名下载链接")))]
    #[allow(dead_code)]
    fn presign_file_stub() {}
    #[utoipa::path(put, path = "/{id}/retention", tag = "storage", description = "所需权限: `sys:file:delete`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "文件 ID")), responses((status = 200, description = "更新文件保留策略")))]
    #[allow(dead_code)]
    fn set_retention_stub() {}
    #[utoipa::path(delete, path = "/{id}", tag = "storage", description = "所需权限: `sys:file:delete`", security(("bearer_auth" = [])), params(("id" = String, Path, description = "文件 ID")), responses((status = 200, description = "软删除文件")))]
    #[allow(dead_code)]
    fn delete_file_stub() {}

    #[derive(OpenApi)]
    #[openapi(
        tags((name = "storage", description = "对象存储与文件管理")),
        paths(
            list_files_stub,
            upload_file_stub,
            gc_files_stub,
            download_file_stub,
            presign_file_stub,
            set_retention_stub,
            delete_file_stub,
        )
    )]
    pub(super) struct StorageApiDoc;
}

/// 返回对象存储路由的 OpenAPI 文档（`mount_prefix` 为实际挂载前缀，如 `"/api/files"`）。
#[cfg(feature = "openapi")]
pub fn openapi(mount_prefix: &str) -> utoipa::openapi::OpenApi {
    crate::openapi::prefix_paths(<storage_openapi::StorageApiDoc as utoipa::OpenApi>::openapi(), mount_prefix)
}
