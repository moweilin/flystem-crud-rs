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
    /// 是否启用内置静态登录页（默认 `false`）
    pub login_page_enabled: bool,
    /// 内置静态登录页挂载路径（默认 `"/login"`）
    pub login_page_path: String,
    /// 内置静态登录页标题（浏览器 `<title>`，默认 `"Flystem 登录"`）
    pub login_page_title: String,
    /// 可选：登录页展示的应用名称（如 `"Flystem Console"`）；未配置时回退使用 `login_page_title`
    pub login_page_app_name: Option<String>,
    /// 可选：登录页 Logo 图片地址（支持 `/...`、`http(s)://...` 或 `data:image/...`）；未配置时不显示 Logo
    pub login_page_logo_url: Option<String>,
    /// 可选：登录页自定义外链样式表 URL（支持 `/...` 或 `http(s)://...`）；未配置时不注入 `<link>`
    pub login_page_css_url: Option<String>,
    /// 可选：登录页自定义内联 CSS 样式片段；未配置时不注入额外 `<style>`
    pub login_page_css: Option<String>,
    /// 允许登录页 `?redirect=` 跳转的跨域 Origin 白名单（如 `["http://localhost:5173"]`）；
    /// 默认空（仅允许站内 `/` 相对路径，防止开放重定向漏洞）
    pub allowed_redirect_origins: Vec<String>,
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
            login_page_enabled: false,
            login_page_path: "/login".to_string(),
            login_page_title: "Flystem 登录".to_string(),
            login_page_app_name: None,
            login_page_logo_url: None,
            login_page_css_url: None,
            login_page_css: None,
            allowed_redirect_origins: Vec::new(),
            policy: AuthSecurityPolicy::default(),
        }
    }
}

impl AuthConfig {
    /// 应用环境变量覆盖：`FLYSTEM_AUTH_REQUIRED`、`FLYSTEM_AUTH_ADMIN_USER`、
    /// `FLYSTEM_AUTH_ADMIN_PASSWORD`、`FLYSTEM_AUTH_FORCE_CHANGE_PASSWORD`、
    /// `FLYSTEM_AUTH_LOGIN_PAGE_ENABLED`、`FLYSTEM_AUTH_LOGIN_PAGE_PATH` 以及 `FLYSTEM_AUTH_*` 策略项。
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
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_LOGIN_PAGE_ENABLED") {
            self.login_page_enabled = matches!(v.as_str(), "1" | "true" | "TRUE");
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_LOGIN_PAGE_PATH") {
            if !v.trim().is_empty() {
                self.login_page_path = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_LOGIN_PAGE_TITLE") {
            if !v.trim().is_empty() {
                self.login_page_title = v;
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_LOGIN_PAGE_APP_NAME") {
            if !v.trim().is_empty() {
                self.login_page_app_name = Some(v);
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_LOGIN_PAGE_LOGO_URL") {
            if !v.trim().is_empty() {
                self.login_page_logo_url = Some(v);
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_LOGIN_PAGE_CSS_URL") {
            if !v.trim().is_empty() {
                self.login_page_css_url = Some(v);
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_LOGIN_PAGE_CSS") {
            if !v.trim().is_empty() {
                self.login_page_css = Some(v);
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_AUTH_ALLOWED_REDIRECT_ORIGINS") {
            let list: Vec<String> = v
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !list.is_empty() {
                self.allowed_redirect_origins = list;
            }
        }
        self.policy.apply_env_overrides();
    }
}
