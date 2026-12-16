use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 通用跨库配置（`[database]`，兼容 PostgreSQL / SQLite / MySQL）。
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
