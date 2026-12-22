//! 生产级 Axum 启动与可观测性工具：优雅停机、`X-Request-Id`、`/healthz` & `/readyz` 探针与可配置 CORS。

use std::net::{IpAddr, SocketAddr};

use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use sea_orm::DatabaseConnection;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tracing::info;
use uuid::Uuid;

use crate::config::ServerConfig;

pub static HEADER_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// 按 [`ServerConfig::cors_origins`] 构建 CORS 中间件（留空时允许任意 Origin）。
pub fn build_cors_layer(cfg: &ServerConfig) -> CorsLayer {
    let base = CorsLayer::new().allow_methods(Any).allow_headers(Any);
    if cfg.cors_origins.is_empty() {
        base.allow_origin(Any)
    } else {
        let origins: Vec<HeaderValue> = cfg
            .cors_origins
            .iter()
            .filter_map(|o| HeaderValue::from_str(o).ok())
            .collect();
        if origins.is_empty() {
            base.allow_origin(Any)
        } else {
            base.allow_origin(AllowOrigin::list(origins))
        }
    }
}

/// `X-Request-Id` 中间件：透传上游 `x-request-id` 或自动生成 UUIDv7，并回写到响应头。
pub async fn request_id_middleware(mut req: Request, next: Next) -> Response {
    let req_id = req
        .headers()
        .get(&HEADER_REQUEST_ID)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::now_v7().to_string());

    if let Ok(hv) = HeaderValue::from_str(&req_id) {
        req.headers_mut().insert(HEADER_REQUEST_ID.clone(), hv);
    }

    let mut resp = next.run(req).await;
    if let Ok(hv) = HeaderValue::from_str(&req_id) {
        resp.headers_mut().insert(HEADER_REQUEST_ID.clone(), hv);
    }
    resp
}

/// 标准健康探针路由：
/// - `GET /healthz`：进程存活探针（Liveness）
/// - `GET /readyz`：就绪探针（Readiness，执行 `db.ping()` 校验数据库连通性）
pub fn health_router(db: DatabaseConnection) -> Router {
    Router::new()
        .route("/healthz", get(handle_healthz))
        .route("/readyz", get(handle_readyz))
        .with_state(db)
}

#[cfg(feature = "openapi")]
#[utoipa::path(
    get,
    path = "/healthz",
    tag = "health",
    responses((status = 200, description = "存活探针（Liveness）"))
)]
#[allow(dead_code)]
fn healthz_openapi_stub() {}

#[cfg(feature = "openapi")]
#[utoipa::path(
    get,
    path = "/readyz",
    tag = "health",
    responses(
        (status = 200, description = "就绪探针（Readiness，校验数据库连通性）"),
        (status = 503, description = "数据库未就绪")
    )
)]
#[allow(dead_code)]
fn readyz_openapi_stub() {}

#[cfg(feature = "openapi")]
#[derive(utoipa::OpenApi)]
#[openapi(
    tags((name = "health", description = "健康检查探针")),
    paths(healthz_openapi_stub, readyz_openapi_stub)
)]
struct HealthApiDoc;

/// 返回内置健康检查探针的 OpenAPI 片段（`/healthz`、`/readyz`）。
#[cfg(feature = "openapi")]
pub fn health_openapi() -> utoipa::openapi::OpenApi {
    <HealthApiDoc as utoipa::OpenApi>::openapi()
}

async fn handle_healthz() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn handle_readyz(State(db): State<DatabaseConnection>) -> impl IntoResponse {
    match db.ping().await {
        Ok(()) => (
            StatusCode::OK,
            Json(serde_json::json!({ "status": "ready", "database": "ok" })),
        ),
        Err(err) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "status": "not_ready", "database": err.to_string() })),
        ),
    }
}

/// 绑定监听地址并启动 Axum 服务，自动支持 `Ctrl+C` 与 Unix `SIGTERM` 优雅停机。
pub async fn serve_with_graceful_shutdown(
    app: Router,
    cfg: &ServerConfig,
) -> Result<(), std::io::Error> {
    let host_ip: IpAddr = cfg
        .host
        .parse()
        .unwrap_or_else(|_| IpAddr::from([0, 0, 0, 0]));
    let addr = SocketAddr::new(host_ip, cfg.port);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!(%addr, "HTTP server listening (graceful shutdown enabled)");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    info!("Shutdown signal received, draining in-flight HTTP requests...");
}
