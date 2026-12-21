use sea_orm::entity::prelude::*;

/// 操作审计日志实体（追加写，不软删）。
#[flystem_seaorm_macros::entity(extends(AppendEntity), prefix_env = "FLYSTEM_SYS_TABLE_PREFIX")]
#[flystem_crud(domain = "sys_audit_log", display_name = "操作审计日志", route = "/system/audit-logs", perm = "sys:audit", ops(List, Page, Count, Exists, Meta, Get))]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "audit_logs")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(indexed)]
    pub actor_id: Option<Uuid>,
    pub actor_name: Option<String>,
    #[sea_orm(indexed)]
    pub action: String,
    #[sea_orm(indexed)]
    pub resource: String,
    pub resource_id: Option<String>,
    pub method: String,
    pub path: String,
    pub status_code: i32,
    #[sea_orm(default_value = 0)]
    pub duration_ms: i64,
    pub ip: Option<String>,
    pub ua: Option<String>,
    #[sea_orm(column_type = "JsonBinary")]
    pub detail: Option<Json>,
}

impl ActiveModelBehavior for ActiveModel {}
