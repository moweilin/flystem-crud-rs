//! Spring Boot 风格的零样板 Axum 服务启动构建器 [`FlystemApp`]。
//!
//! 自动完成日志初始化、配置文件加载（`config.toml` + 环境变量覆盖）、数据库连接、
//! 认证表与全部 `inventory` 自注册业务表自动同步、健康探针、认证路由、自注册 CRUD 路由、
//! 聚合 `_meta`、Swagger UI（`openapi` feature）、防重复提交（`Idempotency-Key`）、
//! 限流、CORS、`X-Request-Id` 与优雅停机。

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use axum::{Router, middleware};
use flystem_auth::AuthConfig;
use flystem_seaorm_core::DatabaseConfig;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use tracing_subscriber::EnvFilter;

use crate::auth::{self, AuthState};
use crate::config::ServerConfig;
use crate::idempotency::{IdempotencyStore, idempotency_middleware};
use crate::rate_limit::{RateLimiter, rate_limit_middleware};
use crate::registry;
use crate::server::{
    build_cors_layer, health_router, request_id_middleware, serve_with_graceful_shutdown,
};

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
type InitHook = Box<
    dyn FnOnce(DatabaseConnection) -> BoxFuture<'static, Result<(), Box<dyn std::error::Error>>>
        + Send,
>;

/// `[app]` 应用信息、路由前缀与文档配置段（运行期决定全站路由前缀，无需重新编译）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppEndpointsConfig {
    /// 应用名称（可由 `FLYSTEM_APP_NAME` 覆盖；未配置时登录页默认回退为当前可执行程序名）
    pub name: Option<String>,
    /// 全局路由前缀（默认 `"/api"`，可由 `FLYSTEM_ROUTE_PREFIX` 环境变量覆盖）
    pub route_prefix: String,
    /// 认证子路径（相对于 `route_prefix`，默认 `"/auth"`，置空关闭）
    pub auth_route: String,
    /// 聚合元信息子路径（相对于 `route_prefix`，默认 `"/_meta"`，置空关闭）
    pub meta_route: String,
    pub swagger_enabled: bool,
    /// 访问 Swagger UI 是否要求先登录（默认 `false`；设为 `true` 且启用登录页时未登录将自动 302 跳转至登录页）
    pub swagger_require_auth: bool,
    /// Swagger UI 子路径（相对于 `route_prefix`，默认 `"/_docs"`）
    pub swagger_docs_path: String,
    /// OpenAPI JSON 子路径（相对于 `route_prefix`，默认 `"/_openapi.json"`）
    pub swagger_json_path: String,
    pub auto_sync_schema: bool,
}

impl Default for AppEndpointsConfig {
    fn default() -> Self {
        Self {
            name: None,
            route_prefix: "/api".to_string(),
            auth_route: "/auth".to_string(),
            meta_route: "/_meta".to_string(),
            swagger_enabled: true,
            swagger_require_auth: false,
            swagger_docs_path: "/_docs".to_string(),
            swagger_json_path: "/_openapi.json".to_string(),
            auto_sync_schema: true,
        }
    }
}

impl AppEndpointsConfig {
    pub fn apply_env_overrides(&mut self) {
        if let Ok(v) = std::env::var("FLYSTEM_APP_NAME") {
            if !v.trim().is_empty() {
                self.name = Some(v);
            }
        }
        if let Ok(v) = std::env::var("FLYSTEM_ROUTE_PREFIX") {
            self.route_prefix = v;
        }
    }
}

/// 标准 `config.toml` 顶层结构（组合各模块自身配置段）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FlystemAppConfig {
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub auth: AuthConfig,
    pub app: AppEndpointsConfig,
}

impl Default for FlystemAppConfig {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                host: "127.0.0.1".to_string(),
                ..Default::default()
            },
            database: DatabaseConfig {
                url: Some("sqlite::memory:".to_string()),
                ..Default::default()
            },
            auth: AuthConfig::default(),
            app: AppEndpointsConfig::default(),
        }
    }
}

/// 通用 Axum CRUD 应用启动构建器。
pub struct FlystemApp {
    config: FlystemAppConfig,
    loaded_config: Option<PathBuf>,
    db: Option<DatabaseConnection>,
    init_hooks: Vec<InitHook>,
    extra_routers: Vec<Router>,
    api_routers: Vec<Router<AuthState>>,
    #[cfg(feature = "openapi")]
    extra_openapis: Vec<utoipa::openapi::OpenApi>,
}

impl FlystemApp {
    /// 自动读取配置文件（`FLYSTEM_CONFIG` 环境变量或当前目录 `config.toml`，缺失时回退默认值）
    /// 并应用标准环境变量覆盖（`DATABASE_URL`、`HOST`、`PORT`、`FLYSTEM_AUTH_*` 等）。
    pub fn from_config() -> Result<Self, Box<dyn std::error::Error>> {
        let (mut config, loaded_config): (FlystemAppConfig, _) = flystem_config::load_or_default(
            flystem_config::DEFAULT_CONFIG_ENV,
            &["config.toml"],
        )?;
        config.server.apply_env_overrides();
        config.database.apply_env_overrides();
        config.auth.apply_env_overrides();
        config.app.apply_env_overrides();
        Ok(Self {
            config,
            loaded_config,
            db: None,
            init_hooks: Vec::new(),
            extra_routers: Vec::new(),
            api_routers: Vec::new(),
            #[cfg(feature = "openapi")]
            extra_openapis: Vec::new(),
        })
    }

    /// 从指定 TOML 配置文件路径加载并应用环境变量覆盖。
    pub fn from_config_file(path: impl AsRef<Path>) -> Result<Self, Box<dyn std::error::Error>> {
        let mut config: FlystemAppConfig = flystem_config::load_toml_file(path.as_ref())?;
        config.server.apply_env_overrides();
        config.database.apply_env_overrides();
        config.auth.apply_env_overrides();
        config.app.apply_env_overrides();
        Ok(Self {
            config,
            loaded_config: Some(path.as_ref().to_path_buf()),
            db: None,
            init_hooks: Vec::new(),
            extra_routers: Vec::new(),
            api_routers: Vec::new(),
            #[cfg(feature = "openapi")]
            extra_openapis: Vec::new(),
        })
    }

    /// 仅从环境变量与内置默认值初始化（不读取 TOML 文件）。
    pub fn from_env() -> Self {
        let mut config = FlystemAppConfig::default();
        config.server.apply_env_overrides();
        config.database.apply_env_overrides();
        config.auth.apply_env_overrides();
        config.app.apply_env_overrides();
        Self {
            config,
            loaded_config: None,
            db: None,
            init_hooks: Vec::new(),
            extra_routers: Vec::new(),
            api_routers: Vec::new(),
            #[cfg(feature = "openapi")]
            extra_openapis: Vec::new(),
        }
    }

    pub fn with_database_url(mut self, url: impl Into<String>) -> Self {
        self.config.database.url = Some(url.into());
        self
    }

    pub fn with_database(mut self, db: DatabaseConnection) -> Self {
        self.db = Some(db);
        self
    }

    pub fn with_server_config(mut self, server: ServerConfig) -> Self {
        self.config.server = server;
        self
    }

    pub fn with_auth_required(mut self, required: bool) -> Self {
        self.config.auth.required = required;
        self
    }

    pub fn with_login_page_enabled(mut self, enabled: bool) -> Self {
        self.config.auth.login_page_enabled = enabled;
        self
    }

    pub fn with_login_page_path(mut self, path: impl Into<String>) -> Self {
        self.config.auth.login_page_path = path.into();
        self
    }

    pub fn with_login_page_app_name(mut self, app_name: impl Into<String>) -> Self {
        self.config.auth.login_page_app_name = Some(app_name.into());
        self
    }

    pub fn with_login_page_logo_url(mut self, logo_url: impl Into<String>) -> Self {
        self.config.auth.login_page_logo_url = Some(logo_url.into());
        self
    }

    pub fn with_login_page_css_url(mut self, css_url: impl Into<String>) -> Self {
        self.config.auth.login_page_css_url = Some(css_url.into());
        self
    }

    pub fn with_login_page_css(mut self, css: impl Into<String>) -> Self {
        self.config.auth.login_page_css = Some(css.into());
        self
    }

    pub fn with_allowed_redirect_origins<I, S>(mut self, origins: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.config.auth.allowed_redirect_origins =
            origins.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_app_name(mut self, name: impl Into<String>) -> Self {
        self.config.app.name = Some(name.into());
        self
    }

    pub fn with_route_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.config.app.route_prefix = prefix.into();
        self
    }

    pub fn with_auth_route(mut self, route: impl Into<String>) -> Self {
        self.config.app.auth_route = route.into();
        self
    }

    pub fn with_meta_route(mut self, route: impl Into<String>) -> Self {
        self.config.app.meta_route = route.into();
        self
    }

    pub fn with_swagger(
        mut self,
        docs_path: impl Into<String>,
        openapi_json_path: impl Into<String>,
    ) -> Self {
        self.config.app.swagger_enabled = true;
        self.config.app.swagger_docs_path = docs_path.into();
        self.config.app.swagger_json_path = openapi_json_path.into();
        self
    }

    pub fn without_swagger(mut self) -> Self {
        self.config.app.swagger_enabled = false;
        self
    }

    pub fn with_swagger_require_auth(mut self, require_auth: bool) -> Self {
        self.config.app.swagger_require_auth = require_auth;
        self
    }

    /// 注册启动期异步初始化钩子（用于预置业务种子数据或自定义建表）。
    pub fn with_init<F, Fut>(mut self, f: F) -> Self
    where
        F: FnOnce(DatabaseConnection) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Box<dyn std::error::Error>>> + Send + 'static,
    {
        self.init_hooks.push(Box::new(move |db| Box::pin(f(db))));
        self
    }

    /// 挂载额外手写的无状态 Axum 路由。
    pub fn with_router(mut self, router: Router) -> Self {
        self.extra_routers.push(router);
        self
    }

    /// 挂载需要 `AuthState`（含数据库连接）并自动套用运行期 `route_prefix` 的业务扩展路由。
    pub fn with_api_router(mut self, router: Router<AuthState>) -> Self {
        self.api_routers.push(router);
        self
    }

    /// 合并额外的 OpenAPI 文档片段到 Swagger UI（如 `flystem_axum::system::openapi("/api/sys")`、`flystem_axum::storage::openapi("/api/files")` 或自定义业务路由文档）。
    #[cfg(feature = "openapi")]
    pub fn with_openapi(mut self, doc: utoipa::openapi::OpenApi) -> Self {
        self.extra_openapis.push(doc);
        self
    }

    /// 完成全部初始化并启动 HTTP 服务（含日志初始化、自动建表、初始管理员引导与优雅停机）。
    ///
    /// 若命令行首参数为 `reset-admin-password`，将自动进入运维重置管理员密码 CLI 模式，
    /// 完成重置（更新哈希 + 解锁 + 吊销旧会话）后直接退出进程，不启动 HTTP 服务。
    pub async fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        let cli_args: Vec<String> = std::env::args().collect();
        if cli_args.get(1).map(String::as_str) == Some("reset-admin-password") {
            return self.run_reset_admin_password_cli(&cli_args[2..]).await;
        }

        let mut default_filter = String::from("info");
        if self.config.database.sql_logging {
            default_filter.push_str(",sea_orm::driver=debug,sea_orm::database::transaction=debug");
        }
        if self.config.database.sqlx_logging {
            default_filter.push_str(",sqlx::query=debug");
        }
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| EnvFilter::new(default_filter)),
            )
            .try_init();

        let db = match self.db {
            Some(conn) => conn,
            None => self.config.database.connect().await?,
        };

        // 1. 认证表同步 + 内置角色 + 初始管理员自动引导（来自 config.toml [auth]）+ 全部自注册业务表自动同步
        if self.config.app.auto_sync_schema {
            flystem_auth::sync_schema(&db).await?;
            flystem_auth::seed_builtin_roles(&db).await?;
            if !self.config.auth.admin_user.trim().is_empty()
                && !self.config.auth.admin_password.trim().is_empty()
            {
                flystem_auth::bootstrap_admin(
                    &db,
                    &self.config.auth.admin_user,
                    &self.config.auth.admin_password,
                    self.config.auth.force_change_password,
                )
                .await?;
            }
            registry::sync_registered_schemas(&db).await?;
        }

        // 2. 执行业务自定义初始化钩子
        for hook in self.init_hooks {
            hook(db.clone()).await?;
        }

        let auth_state = AuthState::new(
            db.clone(),
            self.config.auth.policy.clone(),
            self.config.auth.required,
        );

        let prefix = self.config.app.route_prefix.clone();

        // 3. 装配路由：探针 + 自注册 CRUD + 聚合 _meta + 认证 + Swagger UI + 业务扩展路由
        let mut app = Router::new()
            .merge(health_router(db))
            .merge(registry::auto_router(
                auth_state.clone(),
                &prefix,
                &self.config.app.meta_route,
            ));

        if !self.config.app.auth_route.trim().is_empty() {
            let full_auth = registry::join_route(&prefix, &self.config.app.auth_route);
            app = app.nest(
                &full_auth,
                auth::router::<AuthState>().with_state(auth_state.clone()),
            );
            if self.config.auth.login_page_enabled {
                let mut opts = flystem_auth::LoginPageOptions::from_auth_config(
                    full_auth,
                    &self.config.auth,
                );
                if opts
                    .app_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_none()
                {
                    opts.app_name = resolve_app_name(self.config.app.name.as_deref());
                }
                app = app.merge(auth::login_page_router_with_options(
                    &self.config.auth.login_page_path,
                    opts,
                ));
            }
        }

        let auth_state_for_swagger = auth_state.clone();
        if !self.api_routers.is_empty() {
            let mut api_sub = Router::<AuthState>::new();
            for r in self.api_routers {
                api_sub = api_sub.merge(r);
            }
            if auth_state.auth_required {
                api_sub = api_sub.layer(middleware::from_fn_with_state(
                    auth_state.clone(),
                    auth::require_auth_middleware::<AuthState>,
                ));
            }
            let stateful = api_sub.with_state(auth_state);
            let p = prefix.trim().trim_matches('/');
            if p.is_empty() {
                app = app.merge(stateful);
            } else {
                app = app.nest(&format!("/{p}"), stateful);
            }
        }

        #[cfg(feature = "openapi")]
        if self.config.app.swagger_enabled {
            let full_docs = registry::join_route(&prefix, &self.config.app.swagger_docs_path);
            let full_json = registry::join_route(&prefix, &self.config.app.swagger_json_path);
            let mut doc = registry::auto_openapi_with_options(
                &prefix,
                &self.config.app.auth_route,
                self.extra_openapis,
            );
            if let Some(app_name) = resolve_app_name(self.config.app.name.as_deref()) {
                doc.info.title = if app_name.to_ascii_lowercase().ends_with("api") {
                    app_name
                } else {
                    format!("{app_name} API")
                };
            }
            let login_cfg = if self.config.auth.login_page_enabled
                && !self.config.app.auth_route.trim().is_empty()
            {
                let p = self.config.auth.login_page_path.trim();
                let login_path = if p.is_empty() {
                    "/login".to_string()
                } else if p.starts_with('/') {
                    p.to_string()
                } else {
                    format!("/{p}")
                };
                Some(crate::openapi::SwaggerLoginConfig {
                    login_page_path: login_path,
                    auth_api_base: registry::join_route(&prefix, &self.config.app.auth_route),
                })
            } else {
                None
            };

            let meta_url = if self.config.app.meta_route.trim().is_empty() {
                None
            } else {
                Some(registry::join_route(&prefix, &self.config.app.meta_route))
            };
            let mut swagger = crate::openapi::swagger_router_with_options(
                &full_docs,
                &full_json,
                doc,
                crate::openapi::SwaggerUiOptions {
                    login: login_cfg.clone(),
                    meta_url,
                },
            );
            if self.config.app.swagger_require_auth && self.config.auth.required {
                let guard_state = (
                    auth_state_for_swagger,
                    full_docs.clone(),
                    login_cfg.map(|c| c.login_page_path),
                );
                swagger = swagger.layer(middleware::from_fn_with_state(
                    guard_state,
                    swagger_auth_guard_middleware,
                ));
            }
            app = app.merge(swagger);
        }

        for extra in self.extra_routers {
            app = app.merge(extra);
        }

        // 4. 生产中间件：防重复提交、限流、CORS、X-Request-Id
        if self.config.server.idempotency_ttl_secs > 0 {
            let store = IdempotencyStore::new(self.config.server.idempotency_ttl_secs);
            app = app.layer(middleware::from_fn_with_state(store, idempotency_middleware));
        }
        if self.config.server.rate_limit_rpm > 0 {
            let limiter = RateLimiter::per_minute(self.config.server.rate_limit_rpm);
            app = app.layer(middleware::from_fn_with_state(limiter, rate_limit_middleware));
        }
        app = app
            .layer(build_cors_layer(&self.config.server))
            .layer(middleware::from_fn(request_id_middleware));

        // 5. 打印启动摘要并监听服务
        let base_url = format!("http://{}:{}", self.config.server.host, self.config.server.port);
        tracing::info!("FlystemApp starting on {base_url}");
        match &self.loaded_config {
            Some(path) => {
                let resolved = if path.is_absolute() {
                    path.clone()
                } else {
                    std::env::current_dir()
                        .map(|cwd| cwd.join(path))
                        .unwrap_or_else(|_| path.clone())
                };
                tracing::info!("  Config           : {}", resolved.display());
            }
            None => {
                let cwd = std::env::current_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| ".".to_string());
                tracing::info!("  Config           : (defaults / env; cwd = {cwd})");
            }
        }
        tracing::info!("  Auth required    : {}", self.config.auth.required);
        if self.config.auth.login_page_enabled && !self.config.app.auth_route.trim().is_empty() {
            let p = self.config.auth.login_page_path.trim();
            let login_path = if p.is_empty() {
                "/login".to_string()
            } else if p.starts_with('/') {
                p.to_string()
            } else {
                format!("/{p}")
            };
            tracing::info!("  Login Page       : {base_url}{login_path}");
        }
        #[cfg(feature = "openapi")]
        if self.config.app.swagger_enabled {
            let full_docs = registry::join_route(&prefix, &self.config.app.swagger_docs_path);
            let full_json = registry::join_route(&prefix, &self.config.app.swagger_json_path);
            tracing::info!("  Swagger UI       : {base_url}{full_docs}");
            tracing::info!("  OpenAPI JSON     : {base_url}{full_json}");
        }
        if !self.config.app.meta_route.trim().is_empty() {
            let full_meta = registry::join_route(&prefix, &self.config.app.meta_route);
            tracing::info!("  Aggregated _meta : {base_url}{full_meta}");
        }
        for reg in registry::registered_entities() {
            let full_route = registry::join_route(&prefix, reg.route);
            tracing::info!("  Registered CRUD  : {base_url}{full_route} ({})", reg.domain);
        }

        serve_with_graceful_shutdown(app, &self.config.server).await?;
        Ok(())
    }

    async fn run_reset_admin_password_cli(
        self,
        args: &[String],
    ) -> Result<(), Box<dyn std::error::Error>> {
        let parsed = parse_reset_admin_args(args, &self.config.auth.admin_user)?;
        let Some(opts) = parsed else {
            print_reset_admin_help(&self.config.auth.admin_user);
            return Ok(());
        };

        let db = match self.db {
            Some(conn) => conn,
            None => self.config.database.connect().await?,
        };
        if self.config.app.auto_sync_schema {
            flystem_auth::sync_schema(&db).await?;
            flystem_auth::seed_builtin_roles(&db).await?;
        }

        let (new_pw, generated) = match opts.password {
            Some(p) => (p, false),
            None => (flystem_auth::generate_strong_password(16), true),
        };

        let revoked = flystem_auth::reset_admin_password(
            &db,
            &self.config.auth.policy,
            &opts.username,
            &new_pw,
            opts.force_change,
        )
        .await?;

        println!("管理员 `{}` 密码已重置：", opts.username);
        if generated {
            println!("  新随机密码       : {new_pw}  （仅展示一次，请妥善保存）");
        }
        println!("  账号解锁状态     : 已解锁（失败计数已清零）");
        println!("  已吊销旧会话数   : {revoked}");
        println!("  下次登录强制改密 : {}", opts.force_change);
        Ok(())
    }
}

#[cfg(feature = "openapi")]
async fn swagger_auth_guard_middleware(
    axum::extract::State((auth_state, docs_path, login_page_path)): axum::extract::State<(
        AuthState,
        String,
        Option<String>,
    )>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;

    let authed = match crate::auth::extract_bearer_token(req.headers()) {
        Some(tok) => flystem_auth::service::authenticate_token(
            &auth_state.db,
            &auth_state.policy,
            tok,
        )
        .await
        .ok()
        .flatten()
        .is_some(),
        None => false,
    };

    if authed {
        return next.run(req).await;
    }

    if let Some(login_path) = login_page_path {
        if req.uri().path() == docs_path {
            let target = format!("{login_path}?redirect={docs_path}");
            return axum::response::Redirect::temporary(&target).into_response();
        }
    }

    crate::error::ApiError::unauthorized("访问 API 文档需要先登录").into_response()
}

#[derive(Debug, PartialEq, Eq)]
struct ResetAdminCliOpts {
    username: String,
    password: Option<String>,
    force_change: bool,
}

fn print_reset_admin_help(default_user: &str) {
    println!(
        "用法: <app> reset-admin-password [OPTIONS]\n\n\
         选项:\n\
           --user <USERNAME>      目标管理员用户名（默认取 config.toml auth.admin_user: {default_user}）\n\
           --password <PASSWORD>  指定新密码（需满足 [auth.policy] 复杂度策略）\n\
           --generate             自动生成 16 位强随机密码并在控制台打印一次\n\
           --no-force-change      不强制下次登录修改密码（默认强制改密）\n\
           -h, --help             打印帮助信息"
    );
}

/// 解析 `reset-admin-password` CLI 参数；返回 `Ok(None)` 表示用户请求 `--help`。
fn parse_reset_admin_args(
    args: &[String],
    default_user: &str,
) -> Result<Option<ResetAdminCliOpts>, Box<dyn std::error::Error>> {
    let mut username = default_user.to_string();
    let mut password: Option<String> = None;
    let mut generate = false;
    let mut force_change = true;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(None),
            "--user" => {
                i += 1;
                let val = args.get(i).ok_or("--user 缺少参数值")?;
                username = val.clone();
            }
            "--password" => {
                i += 1;
                let val = args.get(i).ok_or("--password 缺少参数值")?;
                password = Some(val.clone());
            }
            "--generate" => generate = true,
            "--force-change" => force_change = true,
            "--no-force-change" => force_change = false,
            other => {
                return Err(format!(
                    "未知参数 `{other}`，请使用 `reset-admin-password --help` 查看用法"
                )
                .into());
            }
        }
        i += 1;
    }

    if password.is_some() && generate {
        return Err("--password 与 --generate 不能同时指定".into());
    }
    if password.is_none() && !generate {
        return Err("请指定 --password <新密码> 或 --generate（使用 --help 查看用法）".into());
    }
    Ok(Some(ResetAdminCliOpts {
        username,
        password,
        force_change,
    }))
}

fn resolve_app_name(configured_app_name: Option<&str>) -> Option<String> {
    if let Some(name) = configured_app_name.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(name.to_string());
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_login_page_app_name_from_app_name_or_exe() {
        assert_eq!(
            resolve_app_name(Some("  CoupletBot  ")).as_deref(),
            Some("CoupletBot")
        );
        // 未配置 [app].name 时回退到当前可执行程序名
        let fallback = resolve_app_name(None);
        assert!(fallback.as_deref().is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn parses_reset_admin_password_cli_args() {
        let help = parse_reset_admin_args(&["--help".into()], "admin").unwrap();
        assert!(help.is_none());

        let gen_opts = parse_reset_admin_args(&["--generate".into()], "admin")
            .unwrap()
            .unwrap();
        assert_eq!(gen_opts.username, "admin");
        assert!(gen_opts.password.is_none());
        assert!(gen_opts.force_change);

        let custom = parse_reset_admin_args(
            &[
                "--user".into(),
                "superadmin".into(),
                "--password".into(),
                "NewPass@2026!".into(),
                "--no-force-change".into(),
            ],
            "admin",
        )
        .unwrap()
        .unwrap();
        assert_eq!(custom.username, "superadmin");
        assert_eq!(custom.password.as_deref(), Some("NewPass@2026!"));
        assert!(!custom.force_change);

        assert!(parse_reset_admin_args(&[], "admin").is_err());
        assert!(parse_reset_admin_args(&["--password".into(), "A".into(), "--generate".into()], "admin").is_err());
    }
}
