use sea_orm::entity::prelude::*;

/// 带 RBAC 权限保护的图书实体：
/// - 读操作需 `demo:book:read` 权限（`admin` 自动放行）；
/// - 写操作需 `demo:book:write` 权限，且自动将当前登录用户 ID 写入 `created_by` / `updated_by`；
/// - Swagger UI 自动标注 `bearer_auth` 锁图标。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "book", display_name = "图书", perm = "demo:book")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, utoipa::ToSchema)]
#[sea_orm(table_name = "auth_demo_books")]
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
