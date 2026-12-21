use sea_orm::entity::prelude::*;

/// 站内公告/系统通知实体。
#[flystem_seaorm_macros::entity(extends(BaseEntity), prefix_env = "FLYSTEM_SYS_TABLE_PREFIX")]
#[flystem_crud(domain = "sys_notice", display_name = "站内公告", route = "/system/notices", perm = "sys:notice")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "notices")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub title: String,
    #[sea_orm(column_type = "Text")]
    pub content: String,
    /// `announcement` | `alert` | `maintenance`
    #[sea_orm(default_value = "announcement")]
    pub notice_type: String,
    /// `draft` | `published` | `archived`
    #[sea_orm(indexed, default_value = "draft")]
    pub status: String,
    pub published_at: Option<DateTimeUtc>,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
