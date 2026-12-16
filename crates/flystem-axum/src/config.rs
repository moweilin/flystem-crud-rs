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
    /// 允许跨域的 Origin 白名单；留空时默认允许任意 Origin（开发友好，生产建议显式配置）
    pub cors_origins: Vec<String>,
    /// 写/敏感接口每分钟每 IP 最大请求数（0 表示关闭限流，默认 120）
    pub rate_limit_rpm: u32,
    /// 防重复提交 `Idempotency-Key` 结果缓存有效期（秒，默认 300）
    pub idempotency_ttl_secs: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".to_string(),
            port: 3000,
            web_dist_dir: None,
            cors_origins: Vec::new(),
            rate_limit_rpm: 120,
            idempotency_ttl_secs: 300,
        }
    }
}

impl ServerConfig {
    /// 应用环境变量覆盖：`HOST`、`PORT`、`WEB_DIST_DIR`、`CORS_ORIGINS`（逗号分隔）、`RATE_LIMIT_RPM`、`IDEMPOTENCY_TTL_SECS`。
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
        if let Ok(v) = std::env::var("CORS_ORIGINS") {
            let list: Vec<String> = v
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !list.is_empty() {
                self.cors_origins = list;
            }
        }
        if let Some(v) = std::env::var("RATE_LIMIT_RPM")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            self.rate_limit_rpm = v;
        }
        if let Some(v) = std::env::var("IDEMPOTENCY_TTL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            self.idempotency_ttl_secs = v;
        }
    }
}
