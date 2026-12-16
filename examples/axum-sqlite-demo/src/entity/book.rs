use sea_orm::entity::prelude::*;

/// 示例图书实体：领域名使用单数 `"book"`，`display_name` 用于 `_meta.display_name` 与 Swagger UI 友好展示。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "book", display_name = "图书")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, utoipa::ToSchema)]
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
