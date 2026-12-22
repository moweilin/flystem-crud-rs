use sea_orm::entity::prelude::*;

/// 频道/板块实体（与 `category::Entity` 构成 1:N 关联，形成 `book -> category -> section` 3 级关系链，
/// 便于测试多跳关联过滤与多跳 `include` 摘要携带）。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "section", display_name = "频道板块", perm = "demo:section")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[sea_orm(table_name = "demo_sections")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(indexed)]
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    #[sea_orm(default_value = 0)]
    pub sort: i32,
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
    #[sea_orm(has_many)]
    pub categories: HasMany<super::category::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

impl flystem_seaorm_core::DisplayName for Model {
    fn display_name(&self) -> &str {
        &self.name
    }
}
