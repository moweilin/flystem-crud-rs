use sea_orm::entity::prelude::*;

/// 示例图书实体：仅需填写领域名 `"books"`，其余路由前缀、操作集、OpenAPI、数据库与服务端口均由配置文件驱动。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud("books")]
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
