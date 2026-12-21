use sea_orm::entity::prelude::*;

/// 动态系统参数实体（区别于启动期 TOML，支持后台热改、前端公开可见与敏感项加密/脱敏）。
#[flystem_seaorm_macros::entity(extends(BaseEntity), prefix_env = "FLYSTEM_SYS_TABLE_PREFIX")]
#[flystem_crud(domain = "sys_setting", display_name = "系统参数", route = "/system/settings", perm = "sys:setting")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "settings")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(indexed, default_value = "general")]
    pub group_key: String,
    #[sea_orm(unique)]
    pub key: String,
    #[sea_orm(column_type = "Text")]
    pub value: String,
    /// `string` | `int` | `bool` | `json`
    #[sea_orm(default_value = "string")]
    pub value_type: String,
    #[sea_orm(default_value = "")]
    pub description: String,
    /// 是否允许前端免鉴权读取（仅非敏感项生效）
    #[sea_orm(indexed, default_value = false)]
    pub is_public: bool,
    /// 是否敏感项（列表接口自动脱敏；配置了密钥时落库 AES-256-GCM 加密）
    #[sea_orm(default_value = false)]
    pub is_secret: bool,
}

impl ActiveModelBehavior for ActiveModel {}
