use chrono::Utc;
use flystem_seaorm_core::crud::{paginate_select, PageSpec, PagedList};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::entity::audit_log;
use crate::service::SystemError;

#[derive(Debug, Clone)]
pub struct AuditRecordInput {
    pub actor_id: Option<Uuid>,
    pub actor_name: Option<String>,
    pub action: String,
    pub resource: String,
    pub resource_id: Option<String>,
    pub method: String,
    pub path: String,
    pub status_code: i32,
    pub duration_ms: i64,
    pub ip: Option<String>,
    pub ua: Option<String>,
    pub detail: Option<serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
pub struct AuditQuery {
    pub actor_id: Option<Uuid>,
    pub action: Option<String>,
    pub resource: Option<String>,
}

/// 写入一条操作审计日志。
pub async fn record<C: ConnectionTrait>(
    db: &C,
    input: AuditRecordInput,
) -> Result<audit_log::Model, SystemError> {
    let active = audit_log::ActiveModel {
        id: Set(Uuid::now_v7()),
        actor_id: Set(input.actor_id),
        actor_name: Set(input.actor_name),
        action: Set(input.action),
        resource: Set(input.resource),
        resource_id: Set(input.resource_id),
        method: Set(input.method),
        path: Set(input.path),
        status_code: Set(input.status_code),
        duration_ms: Set(input.duration_ms),
        ip: Set(input.ip),
        ua: Set(input.ua),
        detail: Set(input.detail),
        created_at: Set(Utc::now()),
    };
    Ok(active.insert(db).await?)
}

/// 分页查询审计日志。
pub async fn list_logs<C: ConnectionTrait>(
    db: &C,
    query: AuditQuery,
    page: PageSpec,
) -> Result<PagedList<audit_log::Model>, SystemError> {
    let mut select = audit_log::Entity::find().order_by_desc(audit_log::Column::CreatedAt);
    if let Some(aid) = query.actor_id {
        select = select.filter(audit_log::Column::ActorId.eq(aid));
    }
    if let Some(ref action) = query.action {
        if !action.trim().is_empty() {
            select = select.filter(audit_log::Column::Action.eq(action.trim()));
        }
    }
    if let Some(ref res) = query.resource {
        if !res.trim().is_empty() {
            select = select.filter(audit_log::Column::Resource.eq(res.trim()));
        }
    }
    Ok(paginate_select(select, db, page).await?)
}
