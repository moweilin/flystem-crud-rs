use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 通用 Axum HTTP 服务配置（`[server]`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    /// 可选：单进程托管前端静态产物目录（支持 SPA fallback）；留空时可由业务侧自动探测或交由 Caddy/Nginx
    pub web_dist_dir: Option<PathBuf>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".to_string(),
            port: 3000,
            web_dist_dir: None,
        }
    }
}

impl ServerConfig {
    /// 应用环境变量覆盖：`HOST`、`PORT`、`WEB_DIST_DIR`。
    pub fn apply_env_overrides(&mut self) {
        if let Ok(v) = std::env::var("HOST") {
            if !v.trim().is_empty() {
                self.host = v;
            }
        }
        if let Some(p) = std::env::var("PORT").ok().and_then(|s| s.parse().ok()) {
            self.port = p;
        }
        if let Ok(v) = std::env::var("WEB_DIST_DIR") {
            if !v.trim().is_empty() {
                self.web_dist_dir = Some(PathBuf::from(v));
            }
        }
    }
}
