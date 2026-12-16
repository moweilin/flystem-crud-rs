use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// S3 兼容对象存储配置（支持 AWS S3 / MinIO / RustFS / 阿里云 OSS / R2）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct S3Config {
    pub endpoint: Option<String>,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub allow_http: bool,
    pub virtual_hosted_style: bool,
    pub key_prefix: String,
}

impl Default for S3Config {
    fn default() -> Self {
        Self {
            endpoint: None,
            region: "us-east-1".to_string(),
            bucket: String::new(),
            access_key_id: String::new(),
            secret_access_key: String::new(),
            allow_http: true,
            virtual_hosted_style: false,
            key_prefix: String::new(),
        }
    }
}

/// 统一文件存储与自动垃圾回收配置（`[storage]`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    /// 存储后端：`"local"` 或 `"s3"`
    pub backend: String,
    /// 本地磁盘存储根目录（`backend = "local"` 时生效）
    pub local_root: PathBuf,
    /// 单文件最大上传字节数（默认 50 MiB）
    pub max_file_size_bytes: usize,
    /// 可选：公开访问基础 URL（如 CDN 或反代域名）
    pub public_base_url: Option<String>,
    /// 是否启用未引用文件后台自动 GC（仅清理 `retention = "auto_gc"` 的文件）
    pub gc_enabled: bool,
    /// 后台 GC 扫描周期（秒，默认 3600）
    pub gc_interval_secs: u64,
    /// 引用归零 / 孤儿文件宽限期（秒，默认 86400 = 24h，防误删正在编辑中的上传）
    pub orphan_grace_secs: i64,
    /// 单次 GC 最大处理文件数（默认 100）
    pub gc_batch_size: u64,
    /// S3 兼容配置（`backend = "s3"` 时生效）
    pub s3: S3Config,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            backend: "local".to_string(),
            local_root: PathBuf::from("data/uploads"),
            max_file_size_bytes: 50 * 1024 * 1024,
            public_base_url: None,
            gc_enabled: true,
            gc_interval_secs: 3600,
            orphan_grace_secs: 86_400,
            gc_batch_size: 100,
            s3: S3Config::default(),
        }
    }
}

impl StorageConfig {
    /// 应用环境变量覆盖：`FLYSTEM_STORAGE_*`。
    pub fn apply_env_overrides(&mut self) {
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_BACKEND") {
            if !v.trim().is_empty() {
                self.backend = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_LOCAL_ROOT") {
            if !v.trim().is_empty() {
                self.local_root = PathBuf::from(v);
            }
        }
        if let Some(v) = std::env::var("FLYSTEM_STORAGE_MAX_FILE_SIZE_BYTES")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            self.max_file_size_bytes = v;
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_PUBLIC_BASE_URL") {
            if !v.trim().is_empty() {
                self.public_base_url = Some(v);
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_GC_ENABLED") {
            self.gc_enabled = matches!(v.as_str(), "1" | "true" | "TRUE");
        }
        if let Some(v) = std::env::var("FLYSTEM_STORAGE_GC_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            self.gc_interval_secs = v;
        }
        if let Some(v) = std::env::var("FLYSTEM_STORAGE_ORPHAN_GRACE_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            self.orphan_grace_secs = v;
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_S3_ENDPOINT") {
            if !v.trim().is_empty() {
                self.s3.endpoint = Some(v);
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_S3_REGION") {
            if !v.trim().is_empty() {
                self.s3.region = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_S3_BUCKET") {
            if !v.trim().is_empty() {
                self.s3.bucket = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_S3_ACCESS_KEY_ID") {
            if !v.trim().is_empty() {
                self.s3.access_key_id = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_S3_SECRET_ACCESS_KEY") {
            if !v.trim().is_empty() {
                self.s3.secret_access_key = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_S3_ALLOW_HTTP") {
            self.s3.allow_http = matches!(v.as_str(), "1" | "true" | "TRUE");
        }
        if let Ok(v) = std::env::var("FLYSTEM_STORAGE_S3_KEY_PREFIX") {
            self.s3.key_prefix = v;
        }
    }
}
