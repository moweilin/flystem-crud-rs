use sea_orm::entity::prelude::*;

/// 权限点元数据：码→名称/分组（仅供管理页矩阵展示；内容以 domain::perms::REGISTRY 为准，启动时 upsert）。
#[flystem_seaorm_macros::entity(extends(TimestampedEntity), prefix_env = "FLYSTEM_AUTH_TABLE_PREFIX")]
#[flystem_crud(domain = "auth_permission", display_name = "权限点", route = "/auth/permissions", perm = "sys:permission")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "permissions")]
pub struct Model {
    /// 权限码（text 主键，如 `device:view`）
    #[sea_orm(primary_key, auto_increment = false)]
    pub code: String,
    /// 权限名称
    pub name: String,
    /// 权限说明（供管理页展示）
    #[sea_orm(default_value = "")]
    pub description: String,
    /// 分组（总览/监控/设备/事件/系统）
    pub grp: String,
    /// 排序权重
    #[sea_orm(default_value = 0)]
    pub sort: i32,
}

impl ActiveModelBehavior for ActiveModel {}
