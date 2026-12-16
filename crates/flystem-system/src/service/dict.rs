use chrono::Utc;
use flystem_seaorm_core::crud::{next_version, not_deleted};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::entity::{dict_item, dict_type};
use crate::service::SystemError;

#[derive(Debug, Deserialize)]
pub struct CreateDictTypeInput {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateDictTypeInput {
    pub name: Option<String>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct CreateDictItemInput {
    pub type_code: String,
    pub parent_id: Option<Uuid>,
    pub label: String,
    pub value: String,
    #[serde(default)]
    pub sort: i32,
    pub tag_color: Option<String>,
    pub extra: Option<serde_json::Value>,
    #[serde(default)]
    pub is_default: bool,
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateDictItemInput {
    pub parent_id: Option<Uuid>,
    pub label: Option<String>,
    pub value: Option<String>,
    pub sort: Option<i32>,
    pub tag_color: Option<Option<String>>,
    pub extra: Option<Option<serde_json::Value>>,
    pub is_default: Option<bool>,
    pub enabled: Option<bool>,
}

pub async fn list_types<C: ConnectionTrait>(db: &C) -> Result<Vec<dict_type::Model>, SystemError> {
    Ok(dict_type::Entity::find()
        .filter(not_deleted(dict_type::Column::DeletedAt))
        .order_by_asc(dict_type::Column::Code)
        .all(db)
        .await?)
}

pub async fn create_type<C: ConnectionTrait>(
    db: &C,
    input: CreateDictTypeInput,
    actor_id: Option<Uuid>,
) -> Result<dict_type::Model, SystemError> {
    let code = input.code.trim();
    if code.is_empty() || input.name.trim().is_empty() {
        return Err(SystemError::BadRequest("字典编码与名称不能为空".into()));
    }
    let dup = dict_type::Entity::find()
        .filter(dict_type::Column::Code.eq(code))
        .filter(not_deleted(dict_type::Column::DeletedAt))
        .one(db)
        .await?;
    if dup.is_some() {
        return Err(SystemError::Conflict(format!("字典编码 `{code}` 已存在")));
    }
    let now = Utc::now();
    let active = dict_type::ActiveModel {
        id: Set(Uuid::now_v7()),
        code: Set(code.to_string()),
        name: Set(input.name.trim().to_string()),
        description: Set(input.description),
        enabled: Set(input.enabled.unwrap_or(true)),
        deleted_at: Set(0),
        created_at: Set(now),
        created_by: Set(actor_id),
        updated_at: Set(now),
        updated_by: Set(actor_id),
        version: Set(1),
    };
    Ok(active.insert(db).await?)
}

pub async fn update_type<C: ConnectionTrait>(
    db: &C,
    id: Uuid,
    input: UpdateDictTypeInput,
    actor_id: Option<Uuid>,
) -> Result<dict_type::Model, SystemError> {
    let model = dict_type::Entity::find_by_id(id)
        .filter(not_deleted(dict_type::Column::DeletedAt))
        .one(db)
        .await?
        .ok_or_else(|| SystemError::NotFound(id.to_string()))?;
    let next_ver = next_version(model.version);
    let mut active: dict_type::ActiveModel = model.into();
    if let Some(name) = input.name {
        active.name = Set(name);
    }
    if let Some(desc) = input.description {
        active.description = Set(desc);
    }
    if let Some(en) = input.enabled {
        active.enabled = Set(en);
    }
    active.updated_at = Set(Utc::now());
    active.updated_by = Set(actor_id);
    active.version = Set(next_ver);
    Ok(active.update(db).await?)
}

pub async fn soft_delete_type<C: ConnectionTrait>(
    db: &C,
    id: Uuid,
    actor_id: Option<Uuid>,
) -> Result<(), SystemError> {
    let model = dict_type::Entity::find_by_id(id)
        .filter(not_deleted(dict_type::Column::DeletedAt))
        .one(db)
        .await?
        .ok_or_else(|| SystemError::NotFound(id.to_string()))?;
    let now = Utc::now();
    let next_ver = next_version(model.version);
    let mut active: dict_type::ActiveModel = model.into();
    active.deleted_at = Set(now.timestamp());
    active.updated_at = Set(now);
    active.updated_by = Set(actor_id);
    active.version = Set(next_ver);
    active.update(db).await?;
    Ok(())
}

pub async fn list_items_by_type<C: ConnectionTrait>(
    db: &C,
    type_code: &str,
    only_enabled: bool,
) -> Result<Vec<dict_item::Model>, SystemError> {
    let mut q = dict_item::Entity::find()
        .filter(dict_item::Column::TypeCode.eq(type_code))
        .filter(not_deleted(dict_item::Column::DeletedAt))
        .order_by_asc(dict_item::Column::Sort)
        .order_by_asc(dict_item::Column::CreatedAt);
    if only_enabled {
        q = q.filter(dict_item::Column::Enabled.eq(true));
    }
    Ok(q.all(db).await?)
}

pub async fn create_item<C: ConnectionTrait>(
    db: &C,
    input: CreateDictItemInput,
    actor_id: Option<Uuid>,
) -> Result<dict_item::Model, SystemError> {
    if input.type_code.trim().is_empty()
        || input.label.trim().is_empty()
        || input.value.trim().is_empty()
    {
        return Err(SystemError::BadRequest(
            "type_code、label 与 value 不能为空".into(),
        ));
    }
    let now = Utc::now();
    let active = dict_item::ActiveModel {
        id: Set(Uuid::now_v7()),
        type_code: Set(input.type_code.trim().to_string()),
        parent_id: Set(input.parent_id.unwrap_or_else(Uuid::nil)),
        label: Set(input.label.trim().to_string()),
        value: Set(input.value.trim().to_string()),
        sort: Set(input.sort),
        tag_color: Set(input.tag_color),
        extra: Set(input.extra),
        is_default: Set(input.is_default),
        enabled: Set(input.enabled.unwrap_or(true)),
        deleted_at: Set(0),
        created_at: Set(now),
        created_by: Set(actor_id),
        updated_at: Set(now),
        updated_by: Set(actor_id),
        version: Set(1),
    };
    Ok(active.insert(db).await?)
}

pub async fn update_item<C: ConnectionTrait>(
    db: &C,
    id: Uuid,
    input: UpdateDictItemInput,
    actor_id: Option<Uuid>,
) -> Result<dict_item::Model, SystemError> {
    let model = dict_item::Entity::find_by_id(id)
        .filter(not_deleted(dict_item::Column::DeletedAt))
        .one(db)
        .await?
        .ok_or_else(|| SystemError::NotFound(id.to_string()))?;
    let next_ver = next_version(model.version);
    let mut active: dict_item::ActiveModel = model.into();
    if let Some(pid) = input.parent_id {
        active.parent_id = Set(pid);
    }
    if let Some(label) = input.label {
        active.label = Set(label);
    }
    if let Some(val) = input.value {
        active.value = Set(val);
    }
    if let Some(sort) = input.sort {
        active.sort = Set(sort);
    }
    if let Some(color) = input.tag_color {
        active.tag_color = Set(color);
    }
    if let Some(extra) = input.extra {
        active.extra = Set(extra);
    }
    if let Some(def) = input.is_default {
        active.is_default = Set(def);
    }
    if let Some(en) = input.enabled {
        active.enabled = Set(en);
    }
    active.updated_at = Set(Utc::now());
    active.updated_by = Set(actor_id);
    active.version = Set(next_ver);
    Ok(active.update(db).await?)
}

pub async fn soft_delete_item<C: ConnectionTrait>(
    db: &C,
    id: Uuid,
    actor_id: Option<Uuid>,
) -> Result<(), SystemError> {
    let model = dict_item::Entity::find_by_id(id)
        .filter(not_deleted(dict_item::Column::DeletedAt))
        .one(db)
        .await?
        .ok_or_else(|| SystemError::NotFound(id.to_string()))?;
    let now = Utc::now();
    let next_ver = next_version(model.version);
    let mut active: dict_item::ActiveModel = model.into();
    active.deleted_at = Set(now.timestamp());
    active.updated_at = Set(now);
    active.updated_by = Set(actor_id);
    active.version = Set(next_ver);
    active.update(db).await?;
    Ok(())
}
