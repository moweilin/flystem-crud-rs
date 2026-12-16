use chrono::Utc;
use flystem_seaorm_core::crud::{next_version, not_deleted};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::entity::menu;
use crate::service::SystemError;

#[derive(Debug, Clone, Serialize)]
pub struct MenuTreeNode {
    #[serde(flatten)]
    pub menu: menu::Model,
    pub children: Vec<MenuTreeNode>,
}

#[derive(Debug, Deserialize)]
pub struct CreateMenuInput {
    pub parent_id: Option<Uuid>,
    pub menu_type: Option<String>,
    pub name: String,
    pub path: Option<String>,
    pub component: Option<String>,
    pub icon: Option<String>,
    pub permission_code: Option<String>,
    #[serde(default)]
    pub sort: i32,
    pub visible: Option<bool>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateMenuInput {
    pub parent_id: Option<Uuid>,
    pub menu_type: Option<String>,
    pub name: Option<String>,
    pub path: Option<Option<String>>,
    pub component: Option<Option<String>>,
    pub icon: Option<Option<String>>,
    pub permission_code: Option<Option<String>>,
    pub sort: Option<i32>,
    pub visible: Option<bool>,
    pub enabled: Option<bool>,
}

pub async fn list_all<C: ConnectionTrait>(db: &C) -> Result<Vec<menu::Model>, SystemError> {
    Ok(menu::Entity::find()
        .filter(not_deleted(menu::Column::DeletedAt))
        .order_by_asc(menu::Column::Sort)
        .order_by_asc(menu::Column::CreatedAt)
        .all(db)
        .await?)
}

fn build_tree(items: &[menu::Model], parent_id: Uuid) -> Vec<MenuTreeNode> {
    items
        .iter()
        .filter(|m| m.parent_id == parent_id)
        .map(|m| MenuTreeNode {
            menu: m.clone(),
            children: build_tree(items, m.id),
        })
        .collect()
}

/// 按用户权限码集合过滤并构建前端可见菜单树（权限码含 `"*"` 或菜单未绑定权限码时放行）。
pub async fn list_user_menu_tree<C: ConnectionTrait>(
    db: &C,
    permissions: &[String],
) -> Result<Vec<MenuTreeNode>, SystemError> {
    let all = menu::Entity::find()
        .filter(not_deleted(menu::Column::DeletedAt))
        .filter(menu::Column::Enabled.eq(true))
        .filter(menu::Column::Visible.eq(true))
        .order_by_asc(menu::Column::Sort)
        .order_by_asc(menu::Column::CreatedAt)
        .all(db)
        .await?;

    let is_super = permissions.iter().any(|p| p == "*");
    let filtered: Vec<menu::Model> = all
        .into_iter()
        .filter(|m| {
            is_super
                || match m.permission_code.as_deref() {
                    None | Some("") => true,
                    Some(code) => permissions.iter().any(|p| p == code),
                }
        })
        .collect();

    Ok(build_tree(&filtered, Uuid::nil()))
}

pub async fn create_menu<C: ConnectionTrait>(
    db: &C,
    input: CreateMenuInput,
    actor_id: Option<Uuid>,
) -> Result<menu::Model, SystemError> {
    if input.name.trim().is_empty() {
        return Err(SystemError::BadRequest("菜单名称不能为空".into()));
    }
    let now = Utc::now();
    let active = menu::ActiveModel {
        id: Set(Uuid::now_v7()),
        parent_id: Set(input.parent_id.unwrap_or_else(Uuid::nil)),
        menu_type: Set(input.menu_type.unwrap_or_else(|| "menu".to_string())),
        name: Set(input.name.trim().to_string()),
        path: Set(input.path),
        component: Set(input.component),
        icon: Set(input.icon),
        permission_code: Set(input.permission_code.filter(|s| !s.trim().is_empty())),
        sort: Set(input.sort),
        visible: Set(input.visible.unwrap_or(true)),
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

pub async fn update_menu<C: ConnectionTrait>(
    db: &C,
    id: Uuid,
    input: UpdateMenuInput,
    actor_id: Option<Uuid>,
) -> Result<menu::Model, SystemError> {
    let model = menu::Entity::find_by_id(id)
        .filter(not_deleted(menu::Column::DeletedAt))
        .one(db)
        .await?
        .ok_or_else(|| SystemError::NotFound(id.to_string()))?;
    let next_ver = next_version(model.version);
    let mut active: menu::ActiveModel = model.into();
    if let Some(pid) = input.parent_id {
        if pid == id {
            return Err(SystemError::BadRequest("父菜单不能指向自己".into()));
        }
        active.parent_id = Set(pid);
    }
    if let Some(mt) = input.menu_type {
        active.menu_type = Set(mt);
    }
    if let Some(name) = input.name {
        active.name = Set(name);
    }
    if let Some(path) = input.path {
        active.path = Set(path);
    }
    if let Some(comp) = input.component {
        active.component = Set(comp);
    }
    if let Some(icon) = input.icon {
        active.icon = Set(icon);
    }
    if let Some(perm) = input.permission_code {
        active.permission_code = Set(perm);
    }
    if let Some(sort) = input.sort {
        active.sort = Set(sort);
    }
    if let Some(vis) = input.visible {
        active.visible = Set(vis);
    }
    if let Some(en) = input.enabled {
        active.enabled = Set(en);
    }
    active.updated_at = Set(Utc::now());
    active.updated_by = Set(actor_id);
    active.version = Set(next_ver);
    Ok(active.update(db).await?)
}

pub async fn soft_delete_menu<C: ConnectionTrait>(
    db: &C,
    id: Uuid,
    actor_id: Option<Uuid>,
) -> Result<(), SystemError> {
    let model = menu::Entity::find_by_id(id)
        .filter(not_deleted(menu::Column::DeletedAt))
        .one(db)
        .await?
        .ok_or_else(|| SystemError::NotFound(id.to_string()))?;
    let now = Utc::now();
    let next_ver = next_version(model.version);
    let mut active: menu::ActiveModel = model.into();
    active.deleted_at = Set(now.timestamp());
    active.updated_at = Set(now);
    active.updated_by = Set(actor_id);
    active.version = Set(next_ver);
    active.update(db).await?;
    Ok(())
}
