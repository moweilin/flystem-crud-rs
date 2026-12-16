//! 单进程前端静态产物托管（支持 SPA `index.html` fallback）。
//!
//! 适合边缘盒子/单二进制交付场景；云端高并发场景可不配置静态目录，直接由 Caddy/Nginx 托管。

use std::path::{Path, PathBuf};

use axum::Router;
use tower_http::services::{ServeDir, ServeFile};
use tracing::info;

/// 按优先级查找包含 `index.html` 的前端静态产物目录：
/// 1. 显式传入的 `configured`（如来自 TOML 配置或 `WEB_DIST_DIR`）
/// 2. 候选默认目录（如 `["web/build", "web/dist", "web-dist"]`）
pub fn resolve_spa_dir(configured: Option<&Path>, fallback_candidates: &[&str]) -> Option<PathBuf> {
    if let Some(dir) = configured {
        if dir.join("index.html").exists() {
            return Some(dir.to_path_buf());
        }
    }
    fallback_candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.join("index.html").exists())
}

/// 若静态目录存在且包含 `index.html`，为 `Router` 挂载静态文件与 SPA `index.html` fallback；否则原样返回。
pub fn attach_spa_fallback(
    router: Router,
    configured: Option<&Path>,
    fallback_candidates: &[&str],
) -> Router {
    let Some(dir) = resolve_spa_dir(configured, fallback_candidates) else {
        return router;
    };
    info!(dir = %dir.display(), "Serving static web bundle (SPA fallback enabled)");
    let spa = ServeDir::new(&dir).fallback(ServeFile::new(dir.join("index.html")));
    router.fallback_service(spa)
}
