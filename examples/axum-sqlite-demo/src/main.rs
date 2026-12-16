mod crud;
mod entity;

use sea_orm::DatabaseConnection;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    // 所有已生成实体的 handler / _meta / OpenAPI 均通过 inventory 自动注册，
    // FlystemApp 自动装配 DB、Auth、健康检查、防重复提交、限流、CORS 与 Swagger UI。
    flystem_axum::FlystemApp::from_env()
        .with_init(init_schema_and_seed)
        .run()
        .await
}

async fn init_schema_and_seed(db: DatabaseConnection) -> Result<(), Box<dyn std::error::Error>> {
    db.get_schema_builder()
        .register(entity::book::Entity)
        .apply(&db)
        .await?;

    if crud::book::service::count(&db, &Default::default()).await? == 0 {
        crud::book::service::create(
            &db,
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
            &db,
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
