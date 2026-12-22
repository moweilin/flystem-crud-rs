use sea_orm::entity::prelude::*;

/// 图书分类实体（与 `book::Entity` 构成 1:N 关联，便于测试多实体及外键条件查询）。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "category", display_name = "图书分类", perm = "demo:category")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[sea_orm(table_name = "demo_categories")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 所属频道/板块 ID（关联 `demo_sections.id`，可空以兼容未传频道的演示请求）
    #[sea_orm(indexed)]
    pub section_id: Option<Uuid>,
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
    #[sea_orm(belongs_to, from = "section_id", to = "id")]
    pub section: HasOne<super::section::Entity>,
    #[sea_orm(has_many)]
    pub books: HasMany<super::book::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

impl flystem_seaorm_core::DisplayName for Model {
    fn display_name(&self) -> &str {
        &self.name
    }
}
