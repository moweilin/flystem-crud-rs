use sea_orm::entity::prelude::*;

/// 示例笔记实体：领域名使用单数 `"note"`，`display_name` 用于 `_meta.display_name` 与 Swagger UI 友好展示。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "note", display_name = "笔记")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, utoipa::ToSchema)]
#[sea_orm(table_name = "demo_notes")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub title: String,
    pub content: String,
    #[sea_orm(default_value = false)]
    pub pinned: bool,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
