use std::collections::BTreeSet;

use chrono::Utc;
use flystem_seaorm_core::crud::{next_version, not_deleted, paginate_select, PageSpec, PagedList};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::entity::{notice, notice_read};
use crate::service::SystemError;

#[derive(Debug, Clone, Serialize)]
pub struct UserNoticeItem {
    #[serde(flatten)]
    pub notice: notice::Model,
    pub is_read: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateNoticeInput {
    pub title: String,
    pub content: String,
    pub notice_type: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateNoticeInput {
    pub title: Option<String>,
    pub content: Option<String>,
    pub notice_type: Option<String>,
    pub status: Option<String>,
}

pub async fn list_admin<C: ConnectionTrait>(
    db: &C,
    page: PageSpec,
) -> Result<PagedList<notice::Model>, SystemError> {
    let select = notice::Entity::find()
        .filter(not_deleted(notice::Column::DeletedAt))
        .order_by_desc(notice::Column::CreatedAt);
    Ok(paginate_select(select, db, page).await?)
}

pub async fn list_for_user<C: ConnectionTrait>(
    db: &C,
    user_id: Uuid,
    page: PageSpec,
) -> Result<PagedList<UserNoticeItem>, SystemError> {
    let select = notice::Entity::find()
        .filter(not_deleted(notice::Column::DeletedAt))
        .filter(notice::Column::Status.eq("published"))
        .order_by_desc(notice::Column::PublishedAt)
        .order_by_desc(notice::Column::CreatedAt);
    let paged = paginate_select(select, db, page).await?;
    let ids: Vec<Uuid> = paged.items.iter().map(|n| n.id).collect();
    let read_ids: BTreeSet<Uuid> = if ids.is_empty() {
        BTreeSet::new()
    } else {
        notice_read::Entity::find()
            .filter(notice_read::Column::UserId.eq(user_id))
            .filter(notice_read::Column::NoticeId.is_in(ids))
            .all(db)
            .await?
            .into_iter()
            .map(|r| r.notice_id)
            .collect()
    };

    Ok(PagedList {
        items: paged
            .items
            .into_iter()
            .map(|n| {
                let is_read = read_ids.contains(&n.id);
                UserNoticeItem { notice: n, is_read }
            })
            .collect(),
        total: paged.total,
        page: paged.page,
        page_size: paged.page_size,
        included: Default::default(),
    })
}

pub async fn mark_read<C: ConnectionTrait>(
    db: &C,
    notice_id: Uuid,
    user_id: Uuid,
) -> Result<(), SystemError> {
    let existing = notice_read::Entity::find()
        .filter(notice_read::Column::NoticeId.eq(notice_id))
        .filter(notice_read::Column::UserId.eq(user_id))
        .one(db)
        .await?;
    if existing.is_none() {
        let now = Utc::now();
        let active = notice_read::ActiveModel {
            notice_id: Set(notice_id),
            user_id: Set(user_id),
            read_at: Set(now),
            created_at: Set(now),
        };
        active.insert(db).await?;
    }
    Ok(())
}

pub async fn create_notice<C: ConnectionTrait>(
    db: &C,
    input: CreateNoticeInput,
    actor_id: Option<Uuid>,
) -> Result<notice::Model, SystemError> {
    if input.title.trim().is_empty() {
        return Err(SystemError::BadRequest("公告标题不能为空".into()));
    }
    let now = Utc::now();
    let status = input.status.unwrap_or_else(|| "draft".to_string());
    let published_at = if status == "published" {
        Some(now)
    } else {
        None
    };
    let active = notice::ActiveModel {
        id: Set(Uuid::now_v7()),
        title: Set(input.title.trim().to_string()),
        content: Set(input.content),
        notice_type: Set(input
            .notice_type
            .unwrap_or_else(|| "announcement".to_string())),
        status: Set(status),
        published_at: Set(published_at),
        deleted_at: Set(0),
        created_at: Set(now),
        created_by: Set(actor_id),
        updated_at: Set(now),
        updated_by: Set(actor_id),
        version: Set(1),
    };
    Ok(active.insert(db).await?)
}

pub async fn update_notice<C: ConnectionTrait>(
    db: &C,
    id: Uuid,
    input: UpdateNoticeInput,
    actor_id: Option<Uuid>,
) -> Result<notice::Model, SystemError> {
    let model = notice::Entity::find_by_id(id)
        .filter(not_deleted(notice::Column::DeletedAt))
        .one(db)
        .await?
        .ok_or_else(|| SystemError::NotFound(id.to_string()))?;
    let was_published = model.published_at.is_some();
    let next_ver = next_version(model.version);
    let now = Utc::now();
    let mut active: notice::ActiveModel = model.into();
    if let Some(title) = input.title {
        active.title = Set(title);
    }
    if let Some(content) = input.content {
        active.content = Set(content);
    }
    if let Some(nt) = input.notice_type {
        active.notice_type = Set(nt);
    }
    if let Some(st) = input.status {
        if st == "published" && !was_published {
            active.published_at = Set(Some(now));
        }
        active.status = Set(st);
    }
    active.updated_at = Set(now);
    active.updated_by = Set(actor_id);
    active.version = Set(next_ver);
    Ok(active.update(db).await?)
}

pub async fn soft_delete_notice<C: ConnectionTrait>(
    db: &C,
    id: Uuid,
    actor_id: Option<Uuid>,
) -> Result<(), SystemError> {
    let model = notice::Entity::find_by_id(id)
        .filter(not_deleted(notice::Column::DeletedAt))
        .one(db)
        .await?
        .ok_or_else(|| SystemError::NotFound(id.to_string()))?;
    let now = Utc::now();
    let next_ver = next_version(model.version);
    let mut active: notice::ActiveModel = model.into();
    active.deleted_at = Set(now.timestamp());
    active.updated_at = Set(now);
    active.updated_by = Set(actor_id);
    active.version = Set(next_ver);
    active.update(db).await?;
    Ok(())
}
