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

/// `[app]` 路由前缀与文档配置段（运行期决定全站路由前缀，无需重新编译）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppEndpointsConfig {
    /// 全局路由前缀（默认 `"/api"`，可由 `FLYSTEM_ROUTE_PREFIX` 环境变量覆盖）
    pub route_prefix: String,
    /// 认证子路径（相对于 `route_prefix`，默认 `"/auth"`，置空关闭）
    pub auth_route: String,
    /// 聚合元信息子路径（相对于 `route_prefix`，默认 `"/_meta"`，置空关闭）
    pub meta_route: String,
    pub swagger_enabled: bool,
    /// Swagger UI 子路径（相对于 `route_prefix`，默认 `"/_docs"`）
    pub swagger_docs_path: String,
    /// OpenAPI JSON 子路径（相对于 `route_prefix`，默认 `"/_openapi.json"`）
    pub swagger_json_path: String,
    pub auto_sync_schema: bool,
}

impl Default for AppEndpointsConfig {
    fn default() -> Self {
        Self {
            route_prefix: "/api".to_string(),
            auth_route: "/auth".to_string(),
            meta_route: "/_meta".to_string(),
            swagger_enabled: true,
            swagger_docs_path: "/_docs".to_string(),
            swagger_json_path: "/_openapi.json".to_string(),
            auto_sync_schema: true,
        }
    }
}

impl AppEndpointsConfig {
    pub fn apply_env_overrides(&mut self) {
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

    /// 完成全部初始化并启动 HTTP 服务（含日志初始化、自动建表与优雅停机）。
    pub async fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
            )
            .try_init();

        let db = match self.db {
            Some(conn) => conn,
            None => self.config.database.connect().await?,
        };

        // 1. 认证表同步 + 内置角色 + 全部自注册业务表自动同步
        if self.config.app.auto_sync_schema {
            flystem_auth::sync_schema(&db).await?;
            flystem_auth::seed_builtin_roles(&db).await?;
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
        }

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
            app = app.merge(registry::auto_swagger_router(&full_docs, &full_json, &prefix));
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
}
