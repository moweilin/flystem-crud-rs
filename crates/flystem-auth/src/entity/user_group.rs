use sea_orm::entity::prelude::*;

/// 用户↔组关联（多对多连接表，复合主键 user_id+group_id；仅记录创建审计）。
#[flystem_seaorm_macros::base_model(skip(updated_at, updated_by, version))]
#[flystem_seaorm_macros::table_prefix(env = "FLYSTEM_AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "user_groups")]
pub struct Model {
    /// 用户 ID（复合主键之一，FK users 级联删除）
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: Uuid,
    /// 组 ID（复合主键之一，FK groups 级联删除）
    #[sea_orm(primary_key, auto_increment = false)]
    pub group_id: Uuid,
    /// 所属用户
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    /// 所属用户组
    #[sea_orm(belongs_to, from = "group_id", to = "id", on_delete = "Cascade")]
    pub group: BelongsTo<super::group::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
