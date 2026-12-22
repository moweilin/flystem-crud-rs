//! 框架无关的认证与 RBAC 领域服务（登录/登出/会话滑动续期/改密/用户与角色管理）。
//! 兼容 PostgreSQL / SQLite / MySQL，不依赖任何 Web 框架。

use std::collections::BTreeSet;

use chrono::{Duration, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use crate::entity::{group_role, login_log, role, session, user, user_group, user_role};
use crate::policy::{AuthSecurityPolicy, validate_password};
use crate::{bootstrap_admin, hash_password, seed_builtin_roles, verify_password};

/// 已认证主体（含用户模型、扁平化角色名与权限码集合）。
#[derive(Debug, Clone, Serialize)]
pub struct AuthUser {
    pub user: user::Model,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

impl AuthUser {
    pub fn has_permission(&self, perm: &str) -> bool {
        flystem_seaorm_core::permission::has_permission(
            self.is_admin(),
            &self.roles,
            &self.permissions,
            perm,
        )
    }

    pub fn has_any_permission(&self, perms: &[&str]) -> bool {
        flystem_seaorm_core::permission::has_any_permission(
            self.is_admin(),
            &self.roles,
            &self.permissions,
            perms,
        )
    }

    pub fn has_all_permissions(&self, perms: &[&str]) -> bool {
        flystem_seaorm_core::permission::has_all_permissions(
            self.is_admin(),
            &self.roles,
            &self.permissions,
            perms,
        )
    }

    pub fn is_admin(&self) -> bool {
        self.roles.iter().any(|r| r == "admin") || self.permissions.iter().any(|p| p == "*")
    }
}

/// 登录成功响应（含明文一次性会话令牌与过期时间）。
#[derive(Debug, Clone, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub expires_at: String,
    pub user: user::Model,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

/// 创建用户入参。
#[derive(Debug, Deserialize)]
pub struct CreateUserInput {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
}

/// 认证领域错误（与 HTTP 框架解耦，由上层如 `flystem-axum` 映射为状态码）。
#[derive(Debug, Error)]
pub enum AuthError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Unauthorized(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    TooManyRequests(String),
    #[error("{0}")]
    Internal(String),
}

fn sha256_hex(raw: &str) -> String {
    let digest = Sha256::digest(raw.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// 启动引导：按显式参数幂等写入内置角色与默认管理员（便于接入 TOML 配置文件）。
pub async fn bootstrap(
    db: &DatabaseConnection,
    admin_user: &str,
    admin_password: &str,
    force_change_pw: bool,
) -> Result<(), AuthError> {
    seed_builtin_roles(db)
        .await
        .map_err(|e| AuthError::Internal(format!("seed_builtin_roles failed: {e}")))?;

    bootstrap_admin(db, admin_user, admin_password, force_change_pw)
        .await
        .map_err(|e| AuthError::Internal(format!("bootstrap_admin failed: {e}")))?;
    Ok(())
}

/// 启动引导：幂等写入内置角色与默认管理员（读取 `FLYSTEM_AUTH_ADMIN_*` 环境变量）。
pub async fn bootstrap_from_env(
    db: &DatabaseConnection,
    default_admin_password: &str,
) -> Result<(), AuthError> {
    let admin_user =
        std::env::var("FLYSTEM_AUTH_ADMIN_USER").unwrap_or_else(|_| "admin".to_string());
    let admin_pass = std::env::var("FLYSTEM_AUTH_ADMIN_PASSWORD")
        .unwrap_or_else(|_| default_admin_password.to_string());
    let force_change = std::env::var("FLYSTEM_AUTH_FORCE_CHANGE_PASSWORD")
        .map(|v| matches!(v.as_str(), "1" | "true" | "TRUE"))
        .unwrap_or(false);

    bootstrap(db, &admin_user, &admin_pass, force_change).await
}

async fn record_login_log(
    db: &DatabaseConnection,
    user_id: Option<Uuid>,
    username: &str,
    session_id: Option<String>,
    success: bool,
    failure_reason: &str,
    ip: Option<String>,
    ua: Option<String>,
) {
    let now = Utc::now();
    let active = login_log::ActiveModel {
        id: Set(Uuid::now_v7()),
        user_id: Set(user_id),
        username: Set(username.to_string()),
        auth_method: Set("local_password".to_string()),
        provider: Set(None),
        session_id: Set(session_id),
        success: Set(success),
        failure_reason: Set(failure_reason.to_string()),
        ip: Set(ip),
        ua: Set(ua),
        try_at: Set(now),
        created_at: Set(now),
    };
    let _ = active.insert(db).await;
}

/// 扁平化解析用户有效角色与权限码（用户直接角色 ∪ 所属组角色）。
pub async fn resolve_user_rbac(
    db: &DatabaseConnection,
    user_id: Uuid,
) -> Result<(Vec<String>, Vec<String>), AuthError> {
    let mut role_ids: BTreeSet<Uuid> = BTreeSet::new();

    let direct_links = user_role::Entity::find()
        .filter(user_role::Column::UserId.eq(user_id))
        .all(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;
    for link in direct_links {
        role_ids.insert(link.role_id);
    }

    let group_links = user_group::Entity::find()
        .filter(user_group::Column::UserId.eq(user_id))
        .all(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;
    if !group_links.is_empty() {
        let gids: Vec<Uuid> = group_links.into_iter().map(|g| g.group_id).collect();
        let groles = group_role::Entity::find()
            .filter(group_role::Column::GroupId.is_in(gids))
            .all(db)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?;
        for gr in groles {
            role_ids.insert(gr.role_id);
        }
    }

    if role_ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let roles = role::Entity::find()
        .filter(role::Column::Id.is_in(role_ids))
        .filter(role::Column::Enabled.eq(true))
        .filter(role::Column::DeletedAt.eq(0_i64))
        .all(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;

    let mut role_names = Vec::with_capacity(roles.len());
    let mut perms = BTreeSet::new();
    for r in roles {
        role_names.push(r.name);
        if let Some(arr) = r.permissions.as_array() {
            for item in arr {
                if let Some(code) = item.as_str() {
                    perms.insert(code.to_string());
                }
            }
        }
    }
    role_names.sort();
    Ok((role_names, perms.into_iter().collect()))
}

/// 用户名/密码登录（含失败窗口锁定、登录审计与 SHA-256 会话入库）。
pub async fn login(
    db: &DatabaseConnection,
    policy: &AuthSecurityPolicy,
    username: &str,
    password: &str,
    ip: Option<String>,
    ua: Option<String>,
) -> Result<LoginResponse, AuthError> {
    let uname = username.trim();
    if uname.is_empty() || password.is_empty() {
        return Err(AuthError::BadRequest("用户名和密码不能为空".into()));
    }

    let maybe_user = user::Entity::find()
        .filter(user::Column::Username.eq(uname))
        .filter(user::Column::DeletedAt.eq(0_i64))
        .one(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;

    let Some(u) = maybe_user else {
        record_login_log(db, None, uname, None, false, "unknown_user", ip, ua).await;
        return Err(AuthError::Unauthorized("用户名或密码错误".into()));
    };

    if !u.enabled {
        record_login_log(db, Some(u.id), uname, None, false, "disabled", ip, ua).await;
        return Err(AuthError::Forbidden("账号已被停用".into()));
    }

    let now = Utc::now();
    if let Some(locked_until) = u.locked_until {
        if now < locked_until {
            record_login_log(db, Some(u.id), uname, None, false, "locked", ip, ua).await;
            return Err(AuthError::TooManyRequests(format!(
                "账号已锁定，请于 {} 后重试",
                locked_until.to_rfc3339()
            )));
        }
    }

    let valid = u
        .password_hash
        .as_deref()
        .is_some_and(|h| verify_password(password, h));

    if !valid {
        let within_window = u
            .failed_login_at
            .is_some_and(|t| (now - t).num_seconds() <= policy.failed_window_secs);
        let next_count = if within_window {
            u.failed_login_count + 1
        } else {
            1
        };
        let next_locked = if next_count >= policy.max_failed_logins {
            Some(now + Duration::seconds(policy.lockout_secs))
        } else {
            None
        };
        let next_ver = u.version.saturating_add(1);
        let uid = u.id;
        let mut active: user::ActiveModel = u.into();
        active.failed_login_count = Set(next_count);
        active.failed_login_at = Set(Some(now));
        active.locked_until = Set(next_locked);
        active.updated_at = Set(now);
        active.version = Set(next_ver);
        let _ = active.update(db).await;

        record_login_log(db, Some(uid), uname, None, false, "bad_password", ip, ua).await;
        return Err(AuthError::Unauthorized("用户名或密码错误".into()));
    }

    let raw_token = format!("{}{}", Uuid::now_v7().simple(), Uuid::new_v4().simple());
    let token_hash = sha256_hex(&raw_token);
    let expires_at = now + Duration::seconds(policy.session_ttl_secs);
    let abs_expires_at = now + Duration::seconds(policy.session_abs_ttl_secs);

    let sess = session::ActiveModel {
        id: Set(token_hash.clone()),
        user_id: Set(u.id),
        expires_at: Set(expires_at),
        absolute_expires_at: Set(abs_expires_at),
        last_seen_at: Set(now),
        ip: Set(ip.clone()),
        ua: Set(ua.clone()),
        created_at: Set(now),
    };
    sess.insert(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;

    let next_ver = u.version.saturating_add(1);
    let mut active_user: user::ActiveModel = u.into();
    active_user.failed_login_count = Set(0);
    active_user.failed_login_at = Set(None);
    active_user.locked_until = Set(None);
    active_user.last_login_at = Set(Some(now));
    active_user.last_login_ip = Set(ip.clone());
    active_user.updated_at = Set(now);
    active_user.version = Set(next_ver);
    let updated_user = active_user
        .update(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;

    record_login_log(
        db,
        Some(updated_user.id),
        uname,
        Some(token_hash),
        true,
        "",
        ip,
        ua,
    )
    .await;

    let (roles, permissions) = resolve_user_rbac(db, updated_user.id).await?;

    Ok(LoginResponse {
        token: raw_token,
        expires_at: expires_at.to_rfc3339(),
        user: updated_user,
        roles,
        permissions,
    })
}

/// 校验会话令牌并执行滑动续期（不超过绝对过期上限）。
pub async fn authenticate_token(
    db: &DatabaseConnection,
    policy: &AuthSecurityPolicy,
    raw_token: &str,
) -> Result<Option<AuthUser>, AuthError> {
    let token_hash = sha256_hex(raw_token);
    let Some(sess) = session::Entity::find_by_id(token_hash.clone())
        .one(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?
    else {
        return Ok(None);
    };

    let now = Utc::now();
    if now >= sess.expires_at || now >= sess.absolute_expires_at {
        let _ = session::Entity::delete_by_id(token_hash).exec(db).await;
        return Ok(None);
    }

    let Some(u) = user::Entity::find_by_id(sess.user_id)
        .one(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?
    else {
        return Ok(None);
    };
    if !u.enabled || u.deleted_at != 0 {
        return Ok(None);
    }

    let sliding = (now + Duration::seconds(policy.session_ttl_secs)).min(sess.absolute_expires_at);
    let mut active_sess: session::ActiveModel = sess.into();
    active_sess.expires_at = Set(sliding);
    active_sess.last_seen_at = Set(now);
    let _ = active_sess.update(db).await;

    let (roles, permissions) = resolve_user_rbac(db, u.id).await?;
    Ok(Some(AuthUser {
        user: u,
        roles,
        permissions,
    }))
}

/// 吊销指定会话令牌。
pub async fn logout(db: &DatabaseConnection, raw_token: &str) -> Result<(), AuthError> {
    let token_hash = sha256_hex(raw_token);
    session::Entity::delete_by_id(token_hash)
        .exec(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;
    Ok(())
}

/// 修改当前用户密码（校验原密码与新密码安全策略）。
pub async fn change_password(
    db: &DatabaseConnection,
    policy: &AuthSecurityPolicy,
    auth_user: &AuthUser,
    old_password: &str,
    new_password: &str,
) -> Result<(), AuthError> {
    let valid_old = auth_user
        .user
        .password_hash
        .as_deref()
        .is_some_and(|h| verify_password(old_password, h));
    if !valid_old {
        return Err(AuthError::Unauthorized("原密码错误".into()));
    }

    validate_password(&auth_user.user.username, new_password, policy)
        .map_err(AuthError::BadRequest)?;

    let new_hash = hash_password(new_password).map_err(|e| AuthError::Internal(e.to_string()))?;
    let now = Utc::now();
    let next_ver = auth_user.user.version.saturating_add(1);
    let mut active: user::ActiveModel = auth_user.user.clone().into();
    active.password_hash = Set(Some(new_hash));
    active.password_changed_at = Set(Some(now));
    active.must_change_password = Set(false);
    active.updated_at = Set(now);
    active.updated_by = Set(Some(auth_user.user.id));
    active.version = Set(next_ver);
    active
        .update(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;
    Ok(())
}

/// 查询全部未软删用户。
pub async fn list_users(db: &DatabaseConnection) -> Result<Vec<user::Model>, AuthError> {
    user::Entity::find()
        .filter(user::Column::DeletedAt.eq(0_i64))
        .order_by_desc(user::Column::CreatedAt)
        .all(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))
}

/// 创建本地用户并绑定角色（默认绑定 `operator`）。
pub async fn create_user(
    db: &DatabaseConnection,
    policy: &AuthSecurityPolicy,
    actor_id: Uuid,
    input: CreateUserInput,
) -> Result<user::Model, AuthError> {
    let uname = input.username.trim();
    if uname.is_empty() {
        return Err(AuthError::BadRequest("用户名不能为空".into()));
    }
    validate_password(uname, &input.password, policy).map_err(AuthError::BadRequest)?;

    let existing = user::Entity::find()
        .filter(user::Column::Username.eq(uname))
        .filter(user::Column::DeletedAt.eq(0_i64))
        .one(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;
    if existing.is_some() {
        return Err(AuthError::Conflict("用户名已存在".into()));
    }

    let hash = hash_password(&input.password).map_err(|e| AuthError::Internal(e.to_string()))?;
    let now = Utc::now();
    let uid = Uuid::now_v7();
    let active = user::ActiveModel {
        id: Set(uid),
        username: Set(uname.to_string()),
        phone: Set(input.phone),
        email: Set(input.email),
        display_name: Set(input
            .display_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| uname.to_string())),
        password_hash: Set(Some(hash)),
        password_changed_at: Set(Some(now)),
        must_change_password: Set(false),
        source: Set("local".to_string()),
        failed_login_count: Set(0),
        failed_login_at: Set(None),
        locked_until: Set(None),
        last_login_at: Set(None),
        last_login_ip: Set(None),
        enabled: Set(true),
        deleted_at: Set(0),
        created_at: Set(now),
        created_by: Set(Some(actor_id)),
        updated_at: Set(now),
        updated_by: Set(Some(actor_id)),
        version: Set(1),
    };
    let created = active
        .insert(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;

    let role_names = if input.roles.is_empty() {
        vec!["operator".to_string()]
    } else {
        input.roles
    };
    for rname in role_names {
        if let Some(r) = role::Entity::find()
            .filter(role::Column::Name.eq(&rname))
            .filter(role::Column::DeletedAt.eq(0_i64))
            .one(db)
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?
        {
            let link = user_role::ActiveModel {
                user_id: Set(uid),
                role_id: Set(r.id),
                created_at: Set(now),
                created_by: Set(Some(actor_id)),
            };
            let _ = link.insert(db).await;
        }
    }

    Ok(created)
}

/// 查询全部未软删角色。
pub async fn list_roles(db: &DatabaseConnection) -> Result<Vec<role::Model>, AuthError> {
    role::Entity::find()
        .filter(role::Column::DeletedAt.eq(0_i64))
        .order_by_asc(role::Column::Name)
        .all(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use super::*;
    use sea_orm::Database;

    #[tokio::test]
    async fn login_session_rbac_and_password_change_flow() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::sync_schema(&db).await.unwrap();
        bootstrap_from_env(&db, "Admin@Flystem2026").await.unwrap();

        let policy = AuthSecurityPolicy::default();
        let resp = login(
            &db,
            &policy,
            "admin",
            "Admin@Flystem2026",
            Some("127.0.0.1".into()),
            Some("unit-test".into()),
        )
        .await
        .expect("admin login should succeed");

        assert!(resp.roles.contains(&"admin".to_string()));
        assert!(resp.permissions.contains(&"*".to_string()));

        let authed = authenticate_token(&db, &policy, &resp.token)
            .await
            .unwrap()
            .expect("session token should authenticate");
        assert!(authed.is_admin());

        change_password(&db, &policy, &authed, "Admin@Flystem2026", "NewP@ssword2027!")
            .await
            .expect("change password should succeed");

        logout(&db, &resp.token).await.unwrap();
        assert!(authenticate_token(&db, &policy, &resp.token)
            .await
            .unwrap()
            .is_none());
    }
}
