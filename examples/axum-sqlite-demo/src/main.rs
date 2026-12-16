mod crud;
mod entity;

use axum::Router;
use flystem_auth::AuthSecurityPolicy;
use flystem_axum::auth::{AuthState, HasAuthState};
use sea_orm::{Database, DatabaseConnection};
use tracing_subscriber::EnvFilter;

#[derive(Clone)]
struct AppState {
    auth: AuthState,
}

impl HasAuthState for AppState {
    fn auth_state(&self) -> AuthState {
        self.auth.clone()
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let db_url = std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".to_string());
    let db = Database::connect(&db_url).await?;

    init_schema_and_seed(&db).await?;

    let policy = AuthSecurityPolicy::from_env();
    let state = AppState {
        auth: AuthState::new(db.clone(), policy, false),
    };

    let app = Router::new()
        .nest("/api/auth", flystem_axum::auth::router::<AppState>())
        .merge(crud::generated_router::<AppState>())
        .merge(crud::swagger_router::<AppState>())
        .with_state(state)
        .merge(flystem_axum::health_router(db));

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    let server_cfg = flystem_axum::ServerConfig {
        host: "127.0.0.1".to_string(),
        port,
        ..Default::default()
    };

    tracing::info!("flystem-axum-sqlite-demo listening on http://127.0.0.1:{port}");
    tracing::info!("  Swagger UI      : http://127.0.0.1:{port}/api/_docs");
    tracing::info!("  OpenAPI JSON    : http://127.0.0.1:{port}/api/_openapi.json");
    tracing::info!("  Aggregated _meta: http://127.0.0.1:{port}/api/_meta");
    tracing::info!("  Books API       : http://127.0.0.1:{port}/api/books");

    flystem_axum::serve_with_graceful_shutdown(app, &server_cfg).await?;
    Ok(())
}

async fn init_schema_and_seed(db: &DatabaseConnection) -> Result<(), Box<dyn std::error::Error>> {
    // 1. 同步认证表并初始化默认角色
    flystem_auth::sync_schema(db).await?;
    flystem_auth::seed_builtin_roles(db).await?;

    // 2. 同步 demo_books 表
    db.get_schema_builder()
        .register(entity::book::Entity)
        .apply(db)
        .await?;

    // 3. 若表为空则预置 2 条示例数据
    let count = crud::book::service::count(db, &Default::default()).await?;
    if count == 0 {
        crud::book::service::create(
            db,
            crud::book::service::CreateDto {
                title: "Rust 程序设计语言".into(),
                author: "Steve Klabnik".into(),
                price: Some(89.0),
                enabled: Some(true),
            },
            None,
        )
        .await?;
        crud::book::service::create(
            db,
            crud::book::service::CreateDto {
                title: "Flystem CRUD 实战".into(),
                author: "Flystem Team".into(),
                price: Some(59.9),
                enabled: Some(true),
            },
            None,
        )
        .await?;
    }
    Ok(())
}
