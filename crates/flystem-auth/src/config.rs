use serde::{Deserialize, Serialize};

use crate::policy::AuthSecurityPolicy;

/// 通用认证、引导与安全策略配置（`[auth]` / `[auth.policy]`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthConfig {
    /// 是否强制要求业务接口携带有效 Bearer 会话令牌（默认 `true`：引入 `auth` 模块即默认开启认证；如需免登录可显式设为 `false`）
    pub required: bool,
    /// 首次启动自动引导的管理员用户名
    pub admin_user: String,
    /// 首次启动自动引导的管理员密码
    pub admin_password: String,
    /// 首次登录是否强制修改密码
    pub force_change_password: bool,
    /// 密码复杂度、失败锁定与会话有效期策略
    pub policy: AuthSecurityPolicy,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            required: true,
            admin_user: "admin".to_string(),
            admin_password: "Admin@Flystem2026".to_string(),
            force_change_password: false,
            policy: AuthSecurityPolicy::default(),
        }
    }
}

impl AuthConfig {
    /// 应用环境变量覆盖：`FLYSTEM_AUTH_REQUIRED`、`FLYSTEM_AUTH_ADMIN_USER`、
    /// `FLYSTEM_AUTH_ADMIN_PASSWORD`、`FLYSTEM_AUTH_FORCE_CHANGE_PASSWORD` 以及 `FLYSTEM_AUTH_*` 策略项。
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
        self.policy.apply_env_overrides();
    }
}
