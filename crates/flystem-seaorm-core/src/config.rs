use std::path::PathBuf;
#[cfg(feature = "crud")]
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// 通用跨库配置（`[database]`，兼容 PostgreSQL / SQLite / MySQL）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    /// 标准 SeaORM/SQLx 连接串（`postgres://...`、`mysql://...`、`sqlite://...`）；优先于 `sqlite_path`
    pub url: Option<String>,
    /// 本地默认 SQLite 文件路径（当 `url` 为空时生效）
    pub sqlite_path: PathBuf,
    /// 连接池最大连接数（默认 16）
    pub max_connections: u32,
    /// 连接池最小连接数（默认 1）
    pub min_connections: u32,
    /// 建立连接超时秒数（默认 10s）
    pub connect_timeout_secs: u64,
    /// 是否输出 SeaORM 执行 SQL 日志（含内联参数值，经 `sea_orm::driver` / `sea_orm::database::transaction` 输出；
    /// 默认在 debug / `cargo run` 下为 `true`，`--release` 下为 `false`；可由 `config.toml` 或 `DB_SQL_LOGGING` 覆盖）
    pub sql_logging: bool,
    /// 是否输出底层 SQLx 语句日志（默认 `false`；仅在需要 SQLx 原始耗时/行数日志时开启）
    pub sqlx_logging: bool,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: None,
            sqlite_path: PathBuf::from("data/app.db"),
            max_connections: 16,
            min_connections: 1,
            connect_timeout_secs: 10,
            sql_logging: cfg!(debug_assertions),
            sqlx_logging: false,
        }
    }
}

impl DatabaseConfig {
    /// 应用环境变量覆盖：`DATABASE_URL`、`DB_PATH`、`DB_MAX_CONNECTIONS`、`DB_MIN_CONNECTIONS`、`DB_SQL_LOGGING`、`DB_SQLX_LOGGING`。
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
        if let Some(v) = std::env::var("DB_MAX_CONNECTIONS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            self.max_connections = v;
        }
        if let Some(v) = std::env::var("DB_MIN_CONNECTIONS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            self.min_connections = v;
        }
        if let Ok(v) = std::env::var("DB_SQL_LOGGING") {
            self.sql_logging = matches!(v.as_str(), "1" | "true" | "TRUE");
        }
        if let Ok(v) = std::env::var("DB_SQLX_LOGGING") {
            self.sqlx_logging = matches!(v.as_str(), "1" | "true" | "TRUE");
        }
    }

    /// 解析最终连接串；若使用本地 SQLite 文件路径，会自动创建父目录。
    pub fn resolved_url(&self) -> Result<String, std::io::Error> {
        if let Some(ref url) = self.url {
            let trimmed = url.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_string());
            }
        }
        if let Some(parent) = self.sqlite_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let normalized = self.sqlite_path.to_string_lossy().replace('\\', "/");
        Ok(format!("sqlite://{normalized}?mode=rwc"))
    }

    /// 一键连接数据库并应用连接池参数（兼容 PostgreSQL / SQLite / MySQL）。
    #[cfg(feature = "crud")]
    pub async fn connect(&self) -> Result<sea_orm::DatabaseConnection, sea_orm::DbErr> {
        let url = self
            .resolved_url()
            .map_err(|e| sea_orm::DbErr::Custom(format!("prepare sqlite dir failed: {e}")))?;
        let mut opt = sea_orm::ConnectOptions::new(url);
        opt.max_connections(self.max_connections.max(1))
            .min_connections(self.min_connections.min(self.max_connections.max(1)))
            .connect_timeout(Duration::from_secs(self.connect_timeout_secs.max(1)))
            .sqlx_logging(self.sqlx_logging);
        sea_orm::Database::connect(opt).await
    }
}
