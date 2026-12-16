use sea_orm::entity::prelude::*;

/// 示例图书实体：无 `/api` 前缀（由全局 `flystem-crud.toml` 拼接 `route_prefix`），省略 `ops` 默认开启全部 9 项操作。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "books")]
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
