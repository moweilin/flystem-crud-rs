use sea_orm::entity::prelude::*;
use crate::{display_name::DisplayName, enabled::Enabled, hierarchy::Hierarchy, soft_delete::SoftDelete};

/// 用户组实体：RBAC 分组。用户可归属多个组（user_groups），组绑定多个角色（group_roles）；
/// 最终权限 = 用户直接角色（user_roles） ∪ 所属各组角色（group_roles）扁平化去重。
#[seaorm_macros::base_model]
#[seaorm_macros::table_prefix(env = "AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "groups")]
pub struct Model {
    /// 主键（UUID，默认 uuidv7()）
    #[sea_orm(primary_key, auto_increment = false, default_expr = "Expr::cust(\"uuidv7()\")")]
    pub id: Uuid,
    /// 组名。与 `deleted_at` 构成组合唯一索引（0=未删，软删后组名可复用）。
    #[sea_orm(unique_key = "name_deleted")]
    pub name: String,
    /// 显示名（人类可读，当前为中文；name 为标识时承载展示）
    #[sea_orm(default_value = "")]
    pub display_name: String,
    /// 父组 ID（单继承：可用于组织/子组层级）；非空，全 0 UUID（`Uuid::nil()`）表示根组。
    /// 注：nil 哨兵与自引用 FK 不兼容，完整性/防环由 app 校验。
    #[sea_orm(indexed)]
    pub parent_id: Uuid,
    /// 组描述
    #[sea_orm(default_value = "")]
    pub description: String,
    /// 是否启用（true=启用，false=停用；默认 true）
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    /// 软删除时间戳（Unix 秒，数字类型；默认 0=未删除，软删时置当前时间戳）
    #[sea_orm(default_value = 0, unique_key = "name_deleted")]
    pub deleted_at: i64,
    /// 组内用户（经 user_groups）
    #[sea_orm(has_many, via = "user_group")]
    pub users: HasMany<super::user::Entity>,
    /// 组绑定角色（经 group_roles）
    #[sea_orm(has_many, via = "group_role")]
    pub roles: HasMany<super::role::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

impl DisplayName for Model {
    fn display_name(&self) -> &str { &self.display_name }
}

impl SoftDelete for Model {
    fn deleted_at(&self) -> i64 { self.deleted_at }
}

impl Enabled for Model {
    fn is_enabled(&self) -> bool { self.enabled }
}

impl Hierarchy for Model {
    type Id = Uuid;
    const ROOT: Uuid = Uuid::nil();
    fn parent_id(&self) -> Uuid { self.parent_id }
}
