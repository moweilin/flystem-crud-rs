use sea_orm::entity::prelude::*;

/// 组↔角色关联（多对多连接表，复合主键 group_id+role_id；仅记录创建审计）。
/// 组角色经 user_groups 扁平化到用户后，与直接角色合并参与最终权限判断。
#[flystem_seaorm_macros::base_model(skip(updated_at, updated_by, version))]
#[flystem_seaorm_macros::table_prefix(env = "FLYSTEM_AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "group_roles")]
pub struct Model {
    /// 组 ID（复合主键之一，FK groups 级联删除）
    #[sea_orm(primary_key, auto_increment = false)]
    pub group_id: Uuid,
    /// 角色 ID（复合主键之一，FK roles 级联删除）
    #[sea_orm(primary_key, auto_increment = false)]
    pub role_id: Uuid,
    /// 所属用户组
    #[sea_orm(belongs_to, from = "group_id", to = "id", on_delete = "Cascade")]
    pub group: BelongsTo<super::group::Entity>,
    /// 绑定角色
    #[sea_orm(belongs_to, from = "role_id", to = "id", on_delete = "Cascade")]
    pub role: BelongsTo<super::role::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
