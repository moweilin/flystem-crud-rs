use serde::{Deserialize, Serialize};

/// 后台通用系统模块配置（`[system]`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemConfig {
    /// 可选：动态配置敏感项（`is_secret = true`）落库 AES-256-GCM 加密密钥；
    /// 任意非空字符串经 SHA-256 派生为 32 字节密钥，留空时仅在 API 响应层脱敏。
    pub setting_crypto_key: Option<String>,
    /// 是否启用自动写操作审计中间件（默认 `true`）
    pub audit_enabled: bool,
    /// 审计日志建议保留天数（默认 180 天）
    pub audit_retention_days: u32,
}

impl Default for SystemConfig {
    fn default() -> Self {
        Self {
            setting_crypto_key: None,
            audit_enabled: true,
            audit_retention_days: 180,
        }
    }
}

impl SystemConfig {
    /// 应用环境变量覆盖：`FLYSTEM_SETTING_CRYPTO_KEY`、`FLYSTEM_AUDIT_ENABLED`、`FLYSTEM_AUDIT_RETENTION_DAYS`。
    pub fn apply_env_overrides(&mut self) {
        if let Ok(v) = std::env::var("FLYSTEM_SETTING_CRYPTO_KEY") {
            if !v.trim().is_empty() {
                self.setting_crypto_key = Some(v);
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUDIT_ENABLED") {
            self.audit_enabled = matches!(v.as_str(), "1" | "true" | "TRUE");
        }
        if let Some(v) = std::env::var("FLYSTEM_AUDIT_RETENTION_DAYS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            self.audit_retention_days = v;
        }
    }
}
