use sea_orm::entity::prelude::*;

/// 独立插件 `flystem-note-ffi` 的读书笔记实体：
/// 演示独立编译发布的插件模块与 `flystem-catalog-ffi` 并存，共享同一个 `flystem-native-host`。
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
