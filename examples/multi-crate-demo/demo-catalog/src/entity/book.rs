use sea_orm::entity::prelude::*;

/// 目录域实体：图书（位于独立 crate `flystem-demo-catalog`）。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "book", display_name = "图书")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, utoipa::ToSchema)]
#[sea_orm(table_name = "mc_books")]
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
