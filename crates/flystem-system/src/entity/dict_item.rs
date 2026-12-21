use sea_orm::entity::prelude::*;

/// 数据字典项实体（支持 `parent_id = Uuid::nil()` 的扁平与树形级联字典）。
#[flystem_seaorm_macros::entity(extends(BaseEntity), prefix_env = "FLYSTEM_SYS_TABLE_PREFIX")]
#[flystem_crud(domain = "sys_dict_item", display_name = "字典项", route = "/system/dict-items", perm = "sys:dict")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "dict_items")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(indexed)]
    pub type_code: String,
    /// 父级字典项 ID；全 0 UUID（`Uuid::nil()`）表示顶层字典项
    #[sea_orm(indexed)]
    pub parent_id: Uuid,
    pub label: String,
    pub value: String,
    #[sea_orm(default_value = 0)]
    pub sort: i32,
    pub tag_color: Option<String>,
    #[sea_orm(column_type = "JsonBinary")]
    pub extra: Option<Json>,
    #[sea_orm(default_value = false)]
    pub is_default: bool,
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
