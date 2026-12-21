use sea_orm::entity::prelude::*;

/// 仅支持 FFI CRUD 的读书笔记实体（不生成 Axum Handler / OpenAPI）：
/// 演示在复用 `examples/common/catalog` (`book`) 的同时，在同一 `cdylib` 中扩展专属 FFI 实体。
#[flystem_seaorm_macros::entity(extends(BaseEntity))]
#[flystem_crud(domain = "reading_note", display_name = "读书笔记", perm = "demo:reading_note")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "demo_reading_notes")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub book_id: Uuid,
    pub content: String,
    #[sea_orm(default_value = 5)]
    pub rating: i32,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
