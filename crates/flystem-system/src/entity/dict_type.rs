use sea_orm::entity::prelude::*;

/// 数据字典类型实体（如 `order_status`、`paper_preset`）。
#[flystem_seaorm_macros::entity(extends(BaseEntity), prefix_env = "FLYSTEM_SYS_TABLE_PREFIX")]
#[flystem_crud(domain = "sys_dict_type", display_name = "字典类型", route = "/system/dict-types", perm = "sys:dict")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "dict_types")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(unique_key = "code_deleted")]
    pub code: String,
    pub name: String,
    #[sea_orm(default_value = "")]
    pub description: String,
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    #[sea_orm(default_value = 0, unique_key = "code_deleted")]
    pub deleted_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
