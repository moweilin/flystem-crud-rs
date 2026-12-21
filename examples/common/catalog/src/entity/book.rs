use sea_orm::entity::prelude::*;

/// 共享图书领域实体（`flystem-example-catalog`）：
/// - 标注 `perm = "demo:book"`；
/// - 宿主应用开启 `[auth] required = true`（如 `axum-auth-demo`）时自动执行 `401/403` RBAC 拦截与审计列回填；
/// - 宿主应用关闭 `[auth] required = false`（如 `multi-crate-demo`）时自动放行，便于本地调试。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "book", display_name = "图书", perm = "demo:book")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[sea_orm(table_name = "demo_books")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub title: String,
    pub author: String,
    #[sea_orm(default_value = 0.0)]
    pub price: f64,
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
