use sea_orm::entity::prelude::*;

/// 文件业务引用追踪实体：支持一个文件被任意多个业务对象的不同字段引用。
#[flystem_seaorm_macros::entity(extends(LinkEntity), prefix_env = "FLYSTEM_STORAGE_TABLE_PREFIX")]
#[flystem_crud(domain = "storage_file_ref", display_name = "文件引用", route = "/storage/file-refs", perm = "sys:file")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "file_refs")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 关联文件 ID（FK `sys_files.id` 级联删除）
    #[sea_orm(indexed, unique_key = "file_biz_field")]
    pub file_id: Uuid,
    /// 业务类型（如 `user` / `notice` / `order`）
    #[sea_orm(indexed, unique_key = "file_biz_field")]
    pub biz_type: String,
    /// 业务记录 ID
    #[sea_orm(indexed, unique_key = "file_biz_field")]
    pub biz_id: String,
    /// 业务字段名（如 `avatar` / `attachments` / `body`）
    #[sea_orm(default_value = "", unique_key = "file_biz_field")]
    pub field_name: String,
    /// 关联文件
    #[sea_orm(belongs_to, from = "file_id", to = "id", on_delete = "Cascade")]
    pub file: BelongsTo<super::file::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
