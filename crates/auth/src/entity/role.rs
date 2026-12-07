use sea_orm::entity::prelude::*;
use crate::{display_name::DisplayName, enabled::Enabled, hierarchy::Hierarchy, soft_delete::SoftDelete};

/// 角色实体：权限码集合（jsonb 数组，`["*"]` 表示全部权限）。
#[seaorm_macros::base_model]
#[seaorm_macros::table_prefix(env = "AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "roles")]
pub struct Model {
    /// 主键（UUID）
    #[sea_orm(primary_key, auto_increment = false, default_expr = "Expr::cust(\"uuidv7()\")")]
    pub id: Uuid,
    /// 角色名。与 `deleted_at` 构成组合唯一索引（0=未删，软删后角色名可复用）。
    #[sea_orm(unique_key = "name_deleted")]
    pub name: String,
    /// 显示名（人类可读，当前为中文，如 管理员/操作员/只读；name 为英文代码标识）
    #[sea_orm(default_value = "")]
    pub display_name: String,
    /// 角色描述
    #[sea_orm(default_value = "")]
    pub description: String,
    /// 是否系统内置角色（true=不可删除/不可改名；默认 false）
    #[sea_orm(default_value = false)]
    pub is_system: bool,
    /// 父角色 ID（单继承：继承父角色权限）；非空，全 0 UUID（`Uuid::nil()`）表示根角色（不继承其他角色）。
    /// 注：nil 哨兵与自引用 FK 不兼容，完整性/防环由 app 校验。
    #[sea_orm(indexed)]
    pub parent_id: Uuid,
    /// 权限码数组（jsonb；内容以 domain::perms::REGISTRY 为准）
    #[sea_orm(column_type = "JsonBinary", default_expr = "Expr::cust(\"'[]'::jsonb\")")]
    pub permissions: Json,
    /// 是否启用（true=启用，false=停用；默认 true）
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    /// 软删除时间戳（Unix 秒，数字类型；默认 0=未删除，软删时置当前时间戳）
    #[sea_orm(default_value = 0, unique_key = "name_deleted")]
    pub deleted_at: i64,
    /// 直接拥有该角色的用户（经 user_roles）
    #[sea_orm(has_many, via = "user_role")]
    pub users: HasMany<super::user::Entity>,
    /// 绑定该角色的用户组（经 group_roles）
    #[sea_orm(has_many, via = "group_role")]
    pub groups: HasMany<super::group::Entity>,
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
