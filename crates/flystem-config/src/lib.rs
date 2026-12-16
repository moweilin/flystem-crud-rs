//! 通用 TOML 配置加载基础设施（支持 `代码默认值 < TOML 配置文件 < 环境变量` 三层覆盖）。
//!
//! 本 crate 仅提供通用的 TOML 加载与环境变量覆盖工具，不包含具体业务/框架配置结构；
//! 各模块的配置结构体由各自模块独立定义（如 `flystem_axum::ServerConfig`、
//! `flystem_seaorm_core::DatabaseConfig`、`flystem_auth::AuthConfig`），业务侧按需组合。

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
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

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct DummyConfig {
        name: String,
        retries: u32,
    }

    #[test]
    fn parses_partial_toml_with_defaults() {
        let cfg: DummyConfig = toml::from_str("retries = 3").expect("parse toml");
        assert_eq!(cfg.name, "");
        assert_eq!(cfg.retries, 3);
    }
}
