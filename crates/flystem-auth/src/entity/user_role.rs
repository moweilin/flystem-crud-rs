use sea_orm::entity::prelude::*;

/// 用户↔角色关联（多对多连接表，复合主键 user_id+role_id；仅记录创建审计）。
#[flystem_seaorm_macros::base_model(skip(updated_at, updated_by, version))]
#[flystem_seaorm_macros::table_prefix(env = "FLYSTEM_AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "user_roles")]
pub struct Model {
    /// 用户 ID（复合主键之一，FK users 级联删除）
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: Uuid,
    /// 角色 ID（复合主键之一，FK roles 级联删除）
    #[sea_orm(primary_key, auto_increment = false)]
    pub role_id: Uuid,
    /// 所属用户
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    /// 绑定角色
    #[sea_orm(belongs_to, from = "role_id", to = "id", on_delete = "Cascade")]
    pub role: BelongsTo<super::role::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
