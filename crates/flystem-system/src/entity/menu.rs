use sea_orm::entity::prelude::*;

/// 树形菜单/路由资源实体（配合 `flystem-auth` 权限码控制动态菜单与按钮权限）。
#[flystem_seaorm_macros::entity(extends(BaseEntity), prefix_env = "FLYSTEM_SYS_TABLE_PREFIX")]
#[flystem_crud(domain = "sys_menu", display_name = "菜单", route = "/system/menus", perm = "sys:menu")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "menus")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(indexed)]
    pub parent_id: Uuid,
    /// `dir` | `menu` | `button`
    #[sea_orm(default_value = "menu")]
    pub menu_type: String,
    pub name: String,
    pub path: Option<String>,
    pub component: Option<String>,
    pub icon: Option<String>,
    #[sea_orm(indexed)]
    pub permission_code: Option<String>,
    #[sea_orm(default_value = 0)]
    pub sort: i32,
    #[sea_orm(default_value = true)]
    pub visible: bool,
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
