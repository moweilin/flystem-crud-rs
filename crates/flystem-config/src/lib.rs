//! 通用 TOML 配置加载与标准配置段（支持 `代码默认值 < TOML 配置文件 < 环境变量` 三层覆盖）。
//!
//! 推荐采用 **TOML** 格式（Rust 原生生态一致、强类型、无 YAML 缩进/布尔隐式转换陷阱、支持注释与分段）。
//! 业务项目可在自身根配置结构体中通过 `#[serde(default)]` 直接组合 [`ServerConfig`]、[`DatabaseConfig`]、[`AuthConfig`]，
//! 并按需追加业务专属字段。

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 配置加载错误。
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("读取配置文件 {path} 失败: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("解析 TOML 配置文件 {path} 失败: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
}

/// 默认配置文件环境变量名（默认查找 `config.toml`）。
pub const DEFAULT_CONFIG_ENV: &str = "FLYSTEM_CONFIG";

/// 从指定 TOML 文件加载配置。
pub fn load_toml_file<T: DeserializeOwned>(path: impl AsRef<Path>) -> Result<T, ConfigError> {
    let path = path.as_ref();
    let content = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    toml::from_str(&content).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// 按以下顺序加载配置：
/// 1. 若环境变量 `env_key`（如 `FLYSTEM_CONFIG`）已设置，则强制读取该文件（不存在时报错，避免静默回退）；
/// 2. 否则按顺序探测 `default_candidates`（如 `["config.toml"]`），找到第一个存在的文件即读取；
/// 3. 若均不存在，返回 `T::default()`（零配置启动友好）。
///
/// 返回 `(config, loaded_path)`。
pub fn load_or_default<T: DeserializeOwned + Default>(
    env_key: &str,
    default_candidates: &[&str],
) -> Result<(T, Option<PathBuf>), ConfigError> {
    if let Ok(explicit) = std::env::var(env_key) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            let cfg = load_toml_file(&path)?;
            return Ok((cfg, Some(path)));
        }
    }

    for candidate in default_candidates {
        let path = PathBuf::from(candidate);
        if path.exists() {
            let cfg = load_toml_file(&path)?;
            return Ok((cfg, Some(path)));
        }
    }

    Ok((T::default(), None))
}

/// 通用 HTTP 服务配置段（`[server]`）。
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

/// 通用跨库配置段（`[database]`，兼容 PostgreSQL / SQLite / MySQL）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    /// 标准 SeaORM/SQLx 连接串（`postgres://...`、`mysql://...`、`sqlite://...`）；优先于 `sqlite_path`
    pub url: Option<String>,
    /// 本地默认 SQLite 文件路径（当 `url` 为空时生效）
    pub sqlite_path: PathBuf,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: None,
            sqlite_path: PathBuf::from("data/app.db"),
        }
    }
}

impl DatabaseConfig {
    /// 应用环境变量覆盖：`DATABASE_URL`、`DB_PATH`。
    pub fn apply_env_overrides(&mut self) {
        if let Ok(v) = std::env::var("DATABASE_URL") {
            if !v.trim().is_empty() {
                self.url = Some(v);
            }
        }
        if let Ok(v) = std::env::var("DB_PATH") {
            if !v.trim().is_empty() {
                self.sqlite_path = PathBuf::from(v);
            }
        }
    }
}

/// 通用认证与引导配置段（`[auth]`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthConfig {
    /// 是否强制要求业务写接口携带 Bearer 会话令牌（默认 `false`，生产建议 `true`）
    pub required: bool,
    /// 首次启动自动引导的管理员用户名
    pub admin_user: String,
    /// 首次启动自动引导的管理员密码
    pub admin_password: String,
    /// 首次登录是否强制修改密码
    pub force_change_password: bool,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            required: false,
            admin_user: "admin".to_string(),
            admin_password: "Admin@Flystem2026".to_string(),
            force_change_password: false,
        }
    }
}

impl AuthConfig {
    /// 应用环境变量覆盖：`FLYSTEM_AUTH_REQUIRED`、`FLYSTEM_AUTH_ADMIN_USER`、
    /// `FLYSTEM_AUTH_ADMIN_PASSWORD`、`FLYSTEM_AUTH_FORCE_CHANGE_PASSWORD`。
    pub fn apply_env_overrides(&mut self) {
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_REQUIRED") {
            self.required = matches!(v.as_str(), "1" | "true" | "TRUE");
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_ADMIN_USER") {
            if !v.trim().is_empty() {
                self.admin_user = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_ADMIN_PASSWORD") {
            if !v.trim().is_empty() {
                self.admin_password = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_FORCE_CHANGE_PASSWORD") {
            self.force_change_password = matches!(v.as_str(), "1" | "true" | "TRUE");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct SampleAppConfig {
        server: ServerConfig,
        database: DatabaseConfig,
        auth: AuthConfig,
        custom_flag: bool,
    }

    #[test]
    fn parses_partial_toml_with_defaults() {
        let raw = r#"
            custom_flag = true

            [server]
            port = 8080

            [database]
            url = "postgres://user:pass@localhost:5432/demo"

            [auth]
            required = true
            admin_user = "root"
        "#;
        let cfg: SampleAppConfig = toml::from_str(raw).expect("parse toml");
        assert!(cfg.custom_flag);
        assert_eq!(cfg.server.host, "0.0.0.0");
        assert_eq!(cfg.server.port, 8080);
        assert_eq!(
            cfg.database.url.as_deref(),
            Some("postgres://user:pass@localhost:5432/demo")
        );
        assert!(cfg.auth.required);
        assert_eq!(cfg.auth.admin_user, "root");
        assert!(!cfg.auth.force_change_password);
    }
}
