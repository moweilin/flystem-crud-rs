//! Spring Boot 风格的零样板 Axum 服务启动构建器 [`FlystemApp`]。
//!
//! 自动完成数据库连接、认证表初始化、健康探针、认证路由、`inventory` 自注册 CRUD 路由、
//! 聚合 `_meta`、Swagger UI（`openapi` feature）、防重复提交（`Idempotency-Key`）、
//! 限流、CORS、`X-Request-Id` 与优雅停机。

use std::future::Future;
use std::pin::Pin;

use axum::{Router, middleware};
use flystem_auth::AuthSecurityPolicy;
use sea_orm::{Database, DatabaseConnection};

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

/// 通用 Axum CRUD 应用启动构建器。
pub struct FlystemApp {
    database_url: String,
    db: Option<DatabaseConnection>,
    server: ServerConfig,
    auth_required: bool,
    auth_route: Option<String>,
    meta_route: String,
    #[cfg(feature = "openapi")]
    swagger: Option<(&'static str, &'static str)>,
    init_hooks: Vec<InitHook>,
    extra_routers: Vec<Router>,
}

impl FlystemApp {
    /// 从环境变量初始化默认配置：
    /// - `DATABASE_URL`（默认 `sqlite::memory:`）
    /// - `HOST` / `PORT` / `CORS_ORIGINS` / `RATE_LIMIT_RPM` / `IDEMPOTENCY_TTL_SECS`
    /// - `FLYSTEM_AUTH_REQUIRED`（默认 `false`）
    pub fn from_env() -> Self {
        let mut server = ServerConfig {
            host: "127.0.0.1".to_string(),
            ..Default::default()
        };
        server.apply_env_overrides();

        let database_url =
            std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".to_string());
        let auth_required = std::env::var("FLYSTEM_AUTH_REQUIRED")
            .map(|v| matches!(v.as_str(), "1" | "true" | "TRUE"))
            .unwrap_or(false);

        Self {
            database_url,
            db: None,
            server,
            auth_required,
            auth_route: Some("/api/auth".to_string()),
            meta_route: "/api/_meta".to_string(),
            #[cfg(feature = "openapi")]
            swagger: Some(("/api/_docs", "/api/_openapi.json")),
            init_hooks: Vec::new(),
            extra_routers: Vec::new(),
        }
    }

    pub fn with_database_url(mut self, url: impl Into<String>) -> Self {
        self.database_url = url.into();
        self
    }

    pub fn with_database(mut self, db: DatabaseConnection) -> Self {
        self.db = Some(db);
        self
    }

    pub fn with_server_config(mut self, server: ServerConfig) -> Self {
        self.server = server;
        self
    }

    pub fn with_auth_required(mut self, required: bool) -> Self {
        self.auth_required = required;
        self
    }

    pub fn with_auth_route(mut self, route: impl Into<String>) -> Self {
        let r = route.into();
        self.auth_route = if r.trim().is_empty() { None } else { Some(r) };
        self
    }

    pub fn with_meta_route(mut self, route: impl Into<String>) -> Self {
        self.meta_route = route.into();
        self
    }

    #[cfg(feature = "openapi")]
    pub fn with_swagger(
        mut self,
        docs_path: &'static str,
        openapi_json_path: &'static str,
    ) -> Self {
        self.swagger = Some((docs_path, openapi_json_path));
        self
    }

    #[cfg(feature = "openapi")]
    pub fn without_swagger(mut self) -> Self {
        self.swagger = None;
        self
    }

    /// 注册启动期异步初始化钩子（用于同步业务表结构、预置种子数据等）。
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

    /// 完成全部初始化并启动 HTTP 服务（含优雅停机）。
    pub async fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        let db = match self.db {
            Some(conn) => conn,
            None => Database::connect(&self.database_url).await?,
        };

        // 1. 认证表同步与内置角色初始化
        flystem_auth::sync_schema(&db).await?;
        flystem_auth::seed_builtin_roles(&db).await?;

        // 2. 执行业务初始化钩子
        for hook in self.init_hooks {
            hook(db.clone()).await?;
        }

        let policy = AuthSecurityPolicy::from_env();
        let auth_state = AuthState::new(db.clone(), policy, self.auth_required);

        // 3. 装配路由：探针 + 认证 + 自注册 CRUD + 聚合 _meta + Swagger UI + 业务扩展路由
        let mut app = Router::new()
            .merge(health_router(db))
            .merge(registry::auto_router(auth_state.clone(), &self.meta_route));

        if let Some(ref auth_route) = self.auth_route {
            app = app.nest(auth_route, auth::router::<AuthState>().with_state(auth_state));
        }

        #[cfg(feature = "openapi")]
        if let Some((docs_path, json_path)) = self.swagger {
            app = app.merge(registry::auto_swagger_router(docs_path, json_path));
        }

        for extra in self.extra_routers {
            app = app.merge(extra);
        }

        // 4. 生产中间件：防重复提交、限流、CORS、X-Request-Id
        if self.server.idempotency_ttl_secs > 0 {
            let store = IdempotencyStore::new(self.server.idempotency_ttl_secs);
            app = app.layer(middleware::from_fn_with_state(store, idempotency_middleware));
        }
        if self.server.rate_limit_rpm > 0 {
            let limiter = RateLimiter::per_minute(self.server.rate_limit_rpm);
            app = app.layer(middleware::from_fn_with_state(limiter, rate_limit_middleware));
        }
        app = app
            .layer(build_cors_layer(&self.server))
            .layer(middleware::from_fn(request_id_middleware));

        // 5. 打印启动摘要并监听服务
        let base_url = format!("http://{}:{}", self.server.host, self.server.port);
        tracing::info!("FlystemApp starting on {base_url}");
        #[cfg(feature = "openapi")]
        if let Some((docs_path, json_path)) = self.swagger {
            tracing::info!("  Swagger UI       : {base_url}{docs_path}");
            tracing::info!("  OpenAPI JSON     : {base_url}{json_path}");
        }
        if !self.meta_route.trim().is_empty() {
            tracing::info!("  Aggregated _meta : {base_url}{}", self.meta_route);
        }
        for reg in registry::registered_entities() {
            tracing::info!("  Registered CRUD  : {base_url}{} ({})", reg.route, reg.entity);
        }

        serve_with_graceful_shutdown(app, &self.server).await?;
        Ok(())
    }
}
