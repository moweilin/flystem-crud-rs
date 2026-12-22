//! 本地认证（argon2id + 强安全策略）+ OAuth2/OIDC 实体 + bootstrap。
//! auth 相关 SeaORM 实体见 [`entity`]（便于日后将 auth 模块抽离复用）。
pub mod entity;
pub mod crud {
    include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs"));
}
pub mod config;
pub mod policy;
pub mod service;
pub use config::AuthConfig;
pub use flystem_seaorm_core::{
    AppendEntity, BaseEntity, BaseEntityActive, CreatedAt, CreatedBy, DisplayName, Enabled,
    Hierarchy, LinkEntity, LinkEntityActive, SoftDelete, TimestampedEntity, UpdatedAt, UpdatedBy,
    Versioned,
};
pub use policy::{AuthSecurityPolicy, validate_password};
pub use service::{AuthError, AuthUser, CreateUserInput, LoginResponse};
pub use entity::{apply_schema, register_schema, sync_schema};

/// 内置零外部依赖静态登录页模板（由 `AuthConfig::login_page_enabled` 控制是否挂载，默认关闭）。
pub const LOGIN_PAGE_TEMPLATE: &str = include_str!("../assets/login.html");

/// 内置静态登录页渲染参数（支持注入应用名、Logo、自定义 CSS 与跨域重定向白名单）。
#[derive(Debug, Clone)]
pub struct LoginPageOptions {
    pub auth_api_base: String,
    pub title: String,
    pub app_name: Option<String>,
    pub logo_url: Option<String>,
    pub css_url: Option<String>,
    pub custom_css: Option<String>,
    pub allowed_redirect_origins: Vec<String>,
}

impl LoginPageOptions {
    /// 从 [`AuthConfig`] 构建登录页渲染参数。
    pub fn from_auth_config(auth_api_base: impl Into<String>, cfg: &AuthConfig) -> Self {
        Self {
            auth_api_base: auth_api_base.into(),
            title: cfg.login_page_title.clone(),
            app_name: cfg.login_page_app_name.clone(),
            logo_url: cfg.login_page_logo_url.clone(),
            css_url: cfg.login_page_css_url.clone(),
            custom_css: cfg.login_page_css.clone(),
            allowed_redirect_origins: cfg.allowed_redirect_origins.clone(),
        }
    }
}

/// 渲染内置静态登录页 HTML：注入运行期认证 API 前缀（如 `"/api/auth"`）与页面标题（仅允许站内相对路径跳转）。
pub fn render_login_page(auth_api_base: &str, title: &str) -> String {
    render_login_page_with_origins(auth_api_base, title, &[])
}

/// 渲染内置静态登录页 HTML，并注入允许 `?redirect=` 跨域跳转的 Origin 白名单（仅接受 `http://` 或 `https://`）。
pub fn render_login_page_with_origins(
    auth_api_base: &str,
    title: &str,
    allowed_redirect_origins: &[String],
) -> String {
    render_login_page_with_options(&LoginPageOptions {
        auth_api_base: auth_api_base.to_string(),
        title: title.to_string(),
        app_name: None,
        logo_url: None,
        css_url: None,
        custom_css: None,
        allowed_redirect_origins: allowed_redirect_origins.to_vec(),
    })
}

/// 按 [`LoginPageOptions`] 渲染内置静态登录页 HTML（支持自定义应用名、Logo 与 Origin 白名单）。
pub fn render_login_page_with_options(opts: &LoginPageOptions) -> String {
    const DEFAULT_TITLE: &str = "Flystem 登录";
    let base = opts.auth_api_base.trim().trim_end_matches('/');
    let base = if base.is_empty() { "/api/auth" } else { base };

    let app_name_opt = opts
        .app_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let title_trimmed = opts.title.trim();

    let display_name = app_name_opt
        .or_else(|| (!title_trimmed.is_empty()).then_some(title_trimmed))
        .unwrap_or(DEFAULT_TITLE);
    let page_title = match app_name_opt {
        Some(name) if title_trimmed.is_empty() || title_trimmed == DEFAULT_TITLE => {
            format!("{name} — 登录")
        }
        _ if !title_trimmed.is_empty() => title_trimmed.to_string(),
        _ => DEFAULT_TITLE.to_string(),
    };

    let escaped_title = escape_html(&page_title);
    let escaped_app_name = escape_html(display_name);
    let escaped_base = escape_html(base);

    let logo_html = opts
        .logo_url
        .as_deref()
        .map(str::trim)
        .filter(|u| is_safe_logo_url(u))
        .map(|url| {
            format!(
                r#"<div class="logo has-img"><img class="logo-img" src="{}" alt="{}" /></div>"#,
                escape_html(url),
                escaped_app_name
            )
        })
        .unwrap_or_default();

    let mut custom_css_html = String::new();
    if let Some(url) = opts
        .css_url
        .as_deref()
        .map(str::trim)
        .filter(|u| is_safe_stylesheet_url(u))
    {
        custom_css_html.push_str(&format!(
            r#"  <link rel="stylesheet" href="{}" />"#,
            escape_html(url)
        ));
    }
    if let Some(css) = opts
        .custom_css
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !custom_css_html.is_empty() {
            custom_css_html.push('\n');
        }
        let safe_css = escape_inline_style(css);
        custom_css_html.push_str(&format!("  <style>{safe_css}</style>"));
    }

    let normalized_origins: Vec<String> = opts
        .allowed_redirect_origins
        .iter()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| {
            let lower = s.to_ascii_lowercase();
            lower.starts_with("http://") || lower.starts_with("https://")
        })
        .collect();
    let origins_json = serde_json::to_string(&normalized_origins)
        .unwrap_or_else(|_| "[]".to_string())
        .replace('<', "\\u003c");
    LOGIN_PAGE_TEMPLATE
        .replace("__FLYSTEM_AUTH_BASE__", &escaped_base)
        .replace("__FLYSTEM_PAGE_TITLE__", &escaped_title)
        .replace("__FLYSTEM_APP_NAME__", &escaped_app_name)
        .replace("__FLYSTEM_LOGO_HTML__", &logo_html)
        .replace("__FLYSTEM_CUSTOM_CSS__", &custom_css_html)
        .replace("__FLYSTEM_ALLOWED_REDIRECT_ORIGINS__", &origins_json)
}

fn is_safe_logo_url(raw: &str) -> bool {
    if raw.is_empty() {
        return false;
    }
    if raw.starts_with('/') && !raw.starts_with("//") {
        return true;
    }
    let lower = raw.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:image/")
}

fn is_safe_stylesheet_url(raw: &str) -> bool {
    if raw.is_empty() {
        return false;
    }
    if raw.starts_with('/') && !raw.starts_with("//") {
        return true;
    }
    let lower = raw.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn escape_inline_style(raw: &str) -> String {
    // 防止内联 CSS 中出现 `</style>`（不区分大小写）提前闭合标签
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 7 <= bytes.len() && bytes[i..i + 7].eq_ignore_ascii_case(b"</style") {
            out.push_str("<\\/style");
            i += 7;
        } else {
            let ch = raw[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use chrono::Utc;
use password_hash::{SaltString, rand_core::OsRng};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter,
};
use uuid::Uuid;

pub fn hash_password(pw: &str) -> Result<String, password_hash::Error> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default().hash_password(pw.as_bytes(), &salt)?.to_string())
}

pub fn verify_password(pw: &str, hash: &str) -> bool {
    match argon2::PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default().verify_password(pw.as_bytes(), &parsed).is_ok(),
        Err(_) => false,
    }
}

/// 幂等写入内置系统角色（admin / operator / viewer）；兼容 PostgreSQL / SQLite / MySQL。
pub async fn seed_builtin_roles<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    let specs = [
        (
            "admin",
            "系统管理员",
            "拥有全部平台与安全管理权限",
            serde_json::json!(["*"]),
        ),
        (
            "operator",
            "监控操作员",
            "可查看监控看板、回放、设备与处理事件",
            serde_json::json!(["dashboard:view", "live:view", "play:playback", "device:view", "event:view", "event:handle"]),
        ),
        (
            "viewer",
            "只读观察员",
            "只读查看运行总览、实时监控、回放与事件",
            serde_json::json!(["dashboard:view", "live:view", "play:playback", "event:view"]),
        ),
    ];
    let now = Utc::now();
    for (name, display, desc, perms) in specs {
        let existing = entity::role::Entity::find()
            .filter(entity::role::Column::Name.eq(name))
            .filter(entity::role::Column::DeletedAt.eq(0_i64))
            .one(db)
            .await?;
        if let Some(model) = existing {
            let mut active: entity::role::ActiveModel = model.into();
            active.is_system = Set(true);
            active.display_name = Set(display.to_string());
            active.updated_at = Set(now);
            active.update(db).await?;
        } else {
            let active = entity::role::ActiveModel {
                id: Set(Uuid::now_v7()),
                name: Set(name.to_string()),
                display_name: Set(display.to_string()),
                description: Set(desc.to_string()),
                is_system: Set(true),
                parent_id: Set(Uuid::nil()),
                permissions: Set(perms),
                enabled: Set(true),
                deleted_at: Set(0),
                created_at: Set(now),
                created_by: Set(None),
                updated_at: Set(now),
                updated_by: Set(None),
                version: Set(1),
            };
            active.insert(db).await?;
        }
    }
    Ok(())
}

/// 首次引导创建内置管理员账号（幂等；已存在则跳过）；兼容 PostgreSQL / SQLite / MySQL。
pub async fn bootstrap_admin<C: ConnectionTrait>(
    db: &C,
    user: &str,
    pw: &str,
    force_change_pw: bool,
) -> Result<(), DbErr> {
    let exists = entity::user::Entity::find()
        .filter(entity::user::Column::Username.eq(user))
        .filter(entity::user::Column::DeletedAt.eq(0_i64))
        .count(db)
        .await?;
    if exists > 0 {
        return Ok(());
    }
    let hash = hash_password(pw).map_err(|e| DbErr::Custom(e.to_string()))?;
    let uid = Uuid::now_v7();
    let now = Utc::now();
    let new_user = entity::user::ActiveModel {
        id: Set(uid),
        username: Set(user.to_string()),
        phone: Set(None),
        email: Set(None),
        display_name: Set(user.to_string()),
        password_hash: Set(Some(hash)),
        password_changed_at: Set(Some(now)),
        must_change_password: Set(force_change_pw),
        source: Set("local".to_string()),
        failed_login_count: Set(0),
        failed_login_at: Set(None),
        locked_until: Set(None),
        last_login_at: Set(None),
        last_login_ip: Set(None),
        enabled: Set(true),
        deleted_at: Set(0),
        created_at: Set(now),
        created_by: Set(None),
        updated_at: Set(now),
        updated_by: Set(None),
        version: Set(1),
    };
    new_user.insert(db).await?;

    let admin_role = entity::role::Entity::find()
        .filter(entity::role::Column::Name.eq("admin"))
        .filter(entity::role::Column::DeletedAt.eq(0_i64))
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound("builtin admin role not found; call seed_builtin_roles first".to_string()))?;

    let existing_link = entity::user_role::Entity::find()
        .filter(entity::user_role::Column::UserId.eq(uid))
        .filter(entity::user_role::Column::RoleId.eq(admin_role.id))
        .one(db)
        .await?;
    if existing_link.is_none() {
        let link = entity::user_role::ActiveModel {
            user_id: Set(uid),
            role_id: Set(admin_role.id),
            created_at: Set(now),
            created_by: Set(None),
        };
        link.insert(db).await?;
    }
    Ok(())
}

/// 生成满足强安全策略的随机密码（至少包含大写、小写、数字与特殊符号，最小长度 12）。
pub fn generate_strong_password(len: usize) -> String {
    use password_hash::rand_core::RngCore as _;
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const LOWER: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
    const DIGIT: &[u8] = b"23456789";
    const SPECIAL: &[u8] = b"!@#$%^&*-_=+";
    const ALL: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*-_=+";

    let target_len = len.max(12);
    let mut rng = OsRng;
    let mut chars = Vec::with_capacity(target_len);
    chars.push(UPPER[(rng.next_u32() as usize) % UPPER.len()] as char);
    chars.push(LOWER[(rng.next_u32() as usize) % LOWER.len()] as char);
    chars.push(DIGIT[(rng.next_u32() as usize) % DIGIT.len()] as char);
    chars.push(SPECIAL[(rng.next_u32() as usize) % SPECIAL.len()] as char);
    while chars.len() < target_len {
        chars.push(ALL[(rng.next_u32() as usize) % ALL.len()] as char);
    }
    // Fisher-Yates 洗牌打散前 4 位固定字符集位置
    for i in (1..chars.len()).rev() {
        let j = (rng.next_u32() as usize) % (i + 1);
        chars.swap(i, j);
    }
    chars.into_iter().collect()
}

/// 运维重置指定管理员密码：校验复杂度策略、更新 Argon2id 哈希、自动解锁账号、吊销全部旧会话。
///
/// 返回被吊销的旧会话条数。
pub async fn reset_admin_password<C: ConnectionTrait>(
    db: &C,
    policy: &AuthSecurityPolicy,
    username: &str,
    new_password: &str,
    force_change_pw: bool,
) -> Result<u64, AuthError> {
    let uname = username.trim();
    if uname.is_empty() {
        return Err(AuthError::BadRequest("用户名不能为空".to_string()));
    }
    validate_password(uname, new_password, policy).map_err(AuthError::BadRequest)?;

    let user = entity::user::Entity::find()
        .filter(entity::user::Column::Username.eq(uname))
        .filter(entity::user::Column::DeletedAt.eq(0_i64))
        .one(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?
        .ok_or_else(|| AuthError::BadRequest(format!("用户 `{uname}` 不存在")))?;

    let uid = user.id;
    let next_ver = user.version.saturating_add(1);
    let hash = hash_password(new_password).map_err(|e| AuthError::Internal(e.to_string()))?;
    let now = Utc::now();

    let mut active: entity::user::ActiveModel = user.into();
    active.password_hash = Set(Some(hash));
    active.password_changed_at = Set(Some(now));
    active.must_change_password = Set(force_change_pw);
    active.failed_login_count = Set(0);
    active.failed_login_at = Set(None);
    active.locked_until = Set(None);
    active.enabled = Set(true);
    active.updated_at = Set(now);
    active.version = Set(next_ver);
    active
        .update(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?;

    let revoked = entity::session::Entity::delete_many()
        .filter(entity::session::Column::UserId.eq(uid))
        .exec(db)
        .await
        .map_err(|e| AuthError::Internal(e.to_string()))?
        .rows_affected;

    Ok(revoked)
}

#[cfg(test)]
mod tests {
    use super::{Hierarchy, Uuid};
    use sea_orm::EntityName;

    #[test]
    fn table_names_carry_nonempty_prefix() {
        for (t, base) in [
            (crate::entity::user::Entity.table_name(), "users"),
            (crate::entity::role::Entity.table_name(), "roles"),
            (crate::entity::group::Entity.table_name(), "groups"),
            (crate::entity::session::Entity.table_name(), "sessions"),
            (crate::entity::permission::Entity.table_name(), "permissions"),
        ] {
            assert!(t.ends_with(base), "{t} 应以 {base} 结尾");
            assert!(t.len() > base.len(), "前缀须非空：{t}");
        }
    }

    #[test]
    fn base_model_columns_injected() {
        // #[base_model] 注入的基础字段应被 DeriveEntityModel 识别为列（编译期即验证）
        use crate::entity::group::Column as G;
        use crate::entity::role::Column as R;
        use crate::entity::user::Column as U;
        let _ = [U::CreatedAt, U::CreatedBy, U::UpdatedAt, U::UpdatedBy, U::Version];
        let _ = [R::CreatedAt, R::CreatedBy, R::UpdatedAt, R::UpdatedBy, R::Version];
        let _ = [G::CreatedAt, G::CreatedBy, G::UpdatedAt, G::UpdatedBy, G::Version];
    }

    #[test]
    fn base_model_trait_impl() {
        // 完整模型自动满足 BaseModel；裁剪模型满足对应子集 trait
        fn assert_base<T: flystem_seaorm_core::BaseEntity>() {}
        fn assert_link<T: flystem_seaorm_core::LinkEntity>() {}
        fn assert_perm<T: flystem_seaorm_core::TimestampedEntity>() {}
        fn assert_append<T: flystem_seaorm_core::AppendEntity>() {}

        assert_base::<crate::entity::user::Model>();
        assert_base::<crate::entity::role::Model>();
        assert_base::<crate::entity::group::Model>();

        assert_link::<crate::entity::user_role::Model>();
        assert_link::<crate::entity::user_group::Model>();
        assert_link::<crate::entity::group_role::Model>();

        assert_perm::<crate::entity::permission::Model>();

        assert_append::<crate::entity::session::Model>();
        assert_append::<crate::entity::login_log::Model>();
    }

    #[test]
    fn skipped_base_columns_excluded() {
        use sea_orm::{IdenStatic, Iterable};
        fn cols<C: Iterable + IdenStatic>() -> Vec<&'static str> {
            C::iter().map(|c| c.as_str()).collect()
        }

        for link_cols in [
            cols::<crate::entity::user_role::Column>(),
            cols::<crate::entity::user_group::Column>(),
            cols::<crate::entity::group_role::Column>(),
        ] {
            assert!(link_cols.contains(&"created_at"));
            assert!(link_cols.contains(&"created_by"));
            assert!(!link_cols.contains(&"updated_at"));
            assert!(!link_cols.contains(&"updated_by"));
            assert!(!link_cols.contains(&"version"));
        }

        let perm_cols = cols::<crate::entity::permission::Column>();
        assert!(perm_cols.contains(&"created_at"));
        assert!(perm_cols.contains(&"updated_at"));
        assert!(!perm_cols.contains(&"created_by"));
        assert!(!perm_cols.contains(&"updated_by"));
        assert!(!perm_cols.contains(&"version"));

        for append_cols in [
            cols::<crate::entity::session::Column>(),
            cols::<crate::entity::login_log::Column>(),
        ] {
            assert!(append_cols.contains(&"created_at"));
            assert!(!append_cols.contains(&"created_by"));
            assert!(!append_cols.contains(&"updated_at"));
            assert!(!append_cols.contains(&"updated_by"));
            assert!(!append_cols.contains(&"version"));
        }
    }

    #[test]
    fn user_password_hash_not_serialized() {
        let now = sea_orm::prelude::DateTimeUtc::default();
        let u = crate::entity::user::Model {
            id: Uuid::nil(),
            username: "alice".to_string(),
            phone: None,
            email: None,
            display_name: "Alice".to_string(),
            password_hash: Some("$argon2id$secret".to_string()),
            password_changed_at: Some(now),
            must_change_password: false,
            source: "local".to_string(),
            failed_login_count: 0,
            failed_login_at: None,
            locked_until: None,
            last_login_at: Some(now),
            last_login_ip: None,
            enabled: true,
            deleted_at: 0,
            created_at: now,
            created_by: None,
            updated_at: now,
            updated_by: None,
            version: 1,
        };
        let v = serde_json::to_value(&u).expect("serialize user");
        assert_eq!(v["username"], "alice");
        assert!(v.get("password_hash").is_none(), "password_hash 不应出现在序列化结果中");
    }

    #[test]
    fn hierarchy_impls_have_nil_root() {
        fn assert_hierarchy<T: Hierarchy<Id = Uuid>>() {
            assert_eq!(T::ROOT, Uuid::nil());
        }
        assert_hierarchy::<crate::entity::role::Model>();
        assert_hierarchy::<crate::entity::group::Model>();
    }

    #[test]
    fn entity_first_schema_ddl_and_relations() {
        use sea_orm::{DbBackend, Related, Schema};

        fn assert_related<A: Related<B>, B: sea_orm::EntityTrait>() {}
        assert_related::<crate::entity::user::Entity, crate::entity::role::Entity>();
        assert_related::<crate::entity::role::Entity, crate::entity::user::Entity>();
        assert_related::<crate::entity::user::Entity, crate::entity::group::Entity>();
        assert_related::<crate::entity::group::Entity, crate::entity::user::Entity>();
        assert_related::<crate::entity::group::Entity, crate::entity::role::Entity>();
        assert_related::<crate::entity::role::Entity, crate::entity::group::Entity>();
        assert_related::<crate::entity::user::Entity, crate::entity::session::Entity>();
        assert_related::<crate::entity::session::Entity, crate::entity::user::Entity>();
        assert_related::<crate::entity::user::Entity, crate::entity::login_log::Entity>();
        assert_related::<crate::entity::login_log::Entity, crate::entity::user::Entity>();
        assert_related::<crate::entity::user::Entity, crate::entity::oauth_identity::Entity>();
        assert_related::<crate::entity::oauth_identity::Entity, crate::entity::user::Entity>();
        assert_related::<crate::entity::oauth_provider::Entity, crate::entity::oauth_identity::Entity>();
        assert_related::<crate::entity::oauth_identity::Entity, crate::entity::oauth_provider::Entity>();

        for backend in [DbBackend::Postgres, DbBackend::Sqlite, DbBackend::MySql] {
            let schema = Schema::new(backend);
            let builder_dbg = format!("{:?}", crate::register_schema(Schema::new(backend).builder()));
            for tbl in [
                "users",
                "roles",
                "groups",
                "user_roles",
                "user_groups",
                "group_roles",
                "sessions",
                "permissions",
                "login_logs",
                "oauth_providers",
                "oauth_identities",
            ] {
                let prefixed = format!("{}{tbl}", env!("FLYSTEM_AUTH_TABLE_PREFIX"));
                assert!(builder_dbg.contains(&prefixed), "{backend:?} SchemaBuilder 缺少表 {prefixed}");
            }

            let user_sql = backend
                .build(&schema.create_table_from_entity(crate::entity::user::Entity))
                .to_string();
            assert!(user_sql.contains("CURRENT_TIMESTAMP"), "{backend:?} users 应带 CURRENT_TIMESTAMP 默认值: {user_sql}");
            assert!(!user_sql.contains("uuidv7()"), "{backend:?} users 不应含 Postgres 专属 uuidv7(): {user_sql}");

            let role_sql = backend
                .build(&schema.create_table_from_entity(crate::entity::role::Entity))
                .to_string();
            assert!(!role_sql.contains("::jsonb"), "{backend:?} roles 不应含 Postgres 专属 ::jsonb: {role_sql}");

            let user_idx_sql: Vec<String> = schema
                .create_index_from_entity(crate::entity::user::Entity)
                .into_iter()
                .map(|s| backend.build(&s).to_string())
                .collect();
            assert!(
                user_idx_sql.iter().any(|s| s.contains("UNIQUE") && s.contains("username") && s.contains("deleted_at")),
                "{backend:?} users 应生成 username+deleted_at 组合唯一索引: {user_idx_sql:?}"
            );

            let role_idx_sql: Vec<String> = schema
                .create_index_from_entity(crate::entity::role::Entity)
                .into_iter()
                .map(|s| backend.build(&s).to_string())
                .collect();
            assert!(
                role_idx_sql.iter().any(|s| s.contains("UNIQUE") && s.contains("name") && s.contains("deleted_at")),
                "{backend:?} roles 应生成 name+deleted_at 组合唯一索引: {role_idx_sql:?}"
            );

            let ur_sql = backend
                .build(&schema.create_table_from_entity(crate::entity::user_role::Entity))
                .to_string();
            assert!(ur_sql.contains("FOREIGN KEY") && ur_sql.contains("ON DELETE CASCADE"), "{backend:?} user_roles 应带级联外键: {ur_sql}");

            let sess_sql = backend
                .build(&schema.create_table_from_entity(crate::entity::session::Entity))
                .to_string();
            assert!(sess_sql.contains("FOREIGN KEY") && sess_sql.contains("ON DELETE CASCADE"), "{backend:?} sessions 应带级联外键: {sess_sql}");

            let log_sql = backend
                .build(&schema.create_table_from_entity(crate::entity::login_log::Entity))
                .to_string();
            assert!(log_sql.contains("FOREIGN KEY") && log_sql.contains("ON DELETE SET NULL"), "{backend:?} login_logs 应带 ON DELETE SET NULL 外键: {log_sql}");
        }
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn sqlite_sync_seed_and_bootstrap_idempotent() {
        use sea_orm::{Database, EntityTrait};

        let db = Database::connect("sqlite::memory:").await.expect("connect sqlite memory");
        crate::sync_schema(&db).await.expect("sync_schema");
        crate::seed_builtin_roles(&db).await.expect("seed_builtin_roles 1");
        crate::seed_builtin_roles(&db).await.expect("seed_builtin_roles 2");
        crate::bootstrap_admin(&db, "admin", "Adm!n@Secure2026", false)
            .await
            .expect("bootstrap_admin 1");
        crate::bootstrap_admin(&db, "admin", "Adm!n@Secure2026", false)
            .await
            .expect("bootstrap_admin 2");

        let roles = crate::entity::role::Entity::find().all(&db).await.expect("find roles");
        assert_eq!(roles.len(), 3);
        let users = crate::entity::user::Entity::find().all(&db).await.expect("find users");
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].username, "admin");
        assert!(crate::verify_password(
            "Adm!n@Secure2026",
            users[0].password_hash.as_deref().unwrap_or_default()
        ));
    }

    #[test]
    fn login_page_disabled_by_default_and_renders_safely() {
        let cfg = crate::AuthConfig::default();
        assert!(!cfg.login_page_enabled);
        assert_eq!(cfg.login_page_path, "/login");
        assert!(cfg.allowed_redirect_origins.is_empty());

        let html = crate::render_login_page("/api/auth/", "<Demo> & \"Auth\"");
        assert!(html.contains("/api/auth"));
        assert!(!html.contains("__FLYSTEM_AUTH_BASE__"));
        assert!(!html.contains("__FLYSTEM_PAGE_TITLE__"));
        assert!(!html.contains("__FLYSTEM_APP_NAME__"));
        assert!(!html.contains("__FLYSTEM_LOGO_HTML__"));
        assert!(!html.contains("__FLYSTEM_CUSTOM_CSS__"));
        assert!(!html.contains("__FLYSTEM_ALLOWED_REDIRECT_ORIGINS__"));
        assert!(!html.contains("class=\"logo"));
        assert!(!html.contains("<link rel=\"stylesheet\""));
        assert!(html.contains("&lt;Demo&gt; &amp; &quot;Auth&quot;"));
        assert!(html.contains("const ALLOWED_REDIRECT_ORIGINS = [];"));

        let html_with_origins = crate::render_login_page_with_origins(
            "/api/auth",
            "Auth",
            &[
                "http://localhost:5173/".to_string(),
                "https://app.example.com".to_string(),
                "javascript:alert(1)".to_string(),
                "http://evil.test/</script>".to_string(),
            ],
        );
        assert!(html_with_origins.contains("\"http://localhost:5173\""));
        assert!(html_with_origins.contains("\"https://app.example.com\""));
        assert!(!html_with_origins.contains("javascript:alert(1)"));
        assert!(!html_with_origins.contains("</script>\""));

        let branded = crate::render_login_page_with_options(&crate::LoginPageOptions {
            auth_api_base: "/api/auth".to_string(),
            title: "Flystem 登录".to_string(),
            app_name: Some("CoupletBot".to_string()),
            logo_url: Some("/assets/logo.svg".to_string()),
            css_url: Some("/assets/login.css".to_string()),
            custom_css: Some(":root { --primary: #10b981; }</style><script>".to_string()),
            allowed_redirect_origins: vec![],
        });
        assert!(branded.contains("<title>CoupletBot — 登录</title>"));
        assert!(branded.contains("<h1>CoupletBot</h1>"));
        assert!(branded.contains(r#"src="/assets/logo.svg""#));
        assert!(branded.contains(r#"<link rel="stylesheet" href="/assets/login.css" />"#));
        assert!(branded.contains("--primary: #10b981;"));
        assert!(!branded.contains("</style><script>"));

        let unsafe_logo = crate::render_login_page_with_options(&crate::LoginPageOptions {
            auth_api_base: "/api/auth".to_string(),
            title: "Flystem 登录".to_string(),
            app_name: Some("couplet".to_string()),
            logo_url: Some("javascript:alert(1)".to_string()),
            css_url: Some("javascript:alert(2)".to_string()),
            custom_css: None,
            allowed_redirect_origins: vec![],
        });
        assert!(!unsafe_logo.contains("javascript:alert(1)"));
        assert!(!unsafe_logo.contains("javascript:alert(2)"));
        assert!(!unsafe_logo.contains("class=\"logo"));
        assert!(!unsafe_logo.contains("<link rel=\"stylesheet\""));
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn reset_admin_password_updates_hash_unlocks_and_revokes_sessions() {
        use sea_orm::{ActiveModelTrait, ActiveValue::Set, Database};

        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::sync_schema(&db).await.unwrap();
        crate::seed_builtin_roles(&db).await.unwrap();
        crate::bootstrap_admin(&db, "admin", "OldPass@2026!", false)
            .await
            .unwrap();

        let policy = crate::AuthSecurityPolicy::default();
        // 先登录产生会话，并模拟账号被锁定
        let login = crate::service::login(&db, &policy, "admin", "OldPass@2026!", None, None)
            .await
            .unwrap();
        let mut locked: crate::entity::user::ActiveModel = login.user.into();
        locked.failed_login_count = Set(5);
        locked.locked_until = Set(Some(chrono::Utc::now() + chrono::Duration::minutes(15)));
        locked.update(&db).await.unwrap();

        // 弱密码应被策略拦截
        assert!(crate::reset_admin_password(&db, &policy, "admin", "123", true).await.is_err());

        // 使用强随机密码重置：解锁 + 吊销旧会话 + 标记必须改密
        let generated = crate::generate_strong_password(16);
        let revoked = crate::reset_admin_password(&db, &policy, "admin", &generated, true)
            .await
            .unwrap();
        assert_eq!(revoked, 1);

        // 旧令牌失效
        assert!(
            crate::service::authenticate_token(&db, &policy, &login.token)
                .await
                .unwrap()
                .is_none()
        );
        // 新密码可直接登录且账号已解锁
        let relogin = crate::service::login(&db, &policy, "admin", &generated, None, None)
            .await
            .unwrap();
        assert!(relogin.user.must_change_password);
        assert_eq!(relogin.user.failed_login_count, 0);
        assert!(relogin.user.locked_until.is_none());
    }
}

#[cfg(test)]
mod prefix_attr_tests {
    use sea_orm::entity::prelude::*;
    use sea_orm::EntityName;

    #[flystem_seaorm_macros::entity_base]
    pub struct CustomTenantBase {
        #[sea_orm(indexed)]
        pub tenant_id: String,
    }

    #[flystem_seaorm_macros::entity(
        extends(TimestampedEntity, CustomTenantBase),
        prefix_env = "FLYSTEM_AUTH_TABLE_PREFIX"
    )]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "widget", schema_name = "myschema", comment = "测试表")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
    }

    impl ActiveModelBehavior for ActiveModel {}

    #[test]
    fn forwards_schema_and_comment_and_custom_entity_base() {
        fn read_tenant_generic<T: CustomTenantBase>(e: &T) -> &str {
            e.tenant_id()
        }
        fn read_tenant_dyn(e: &dyn CustomTenantBase) -> &str {
            e.tenant_id()
        }
        fn update_tenant_dyn(e: &mut dyn CustomTenantBase, tid: &str) {
            e.set_tenant_id(tid.to_string());
        }
        fn stamp_active_tenant<A: CustomTenantBaseActive>(a: &mut A, tid: &str) {
            a.set_tenant_id(tid.to_string());
        }

        assert_eq!(Entity.schema_name(), Some("myschema"));
        assert_eq!(Entity.comment(), Some("测试表"));
        assert!(Entity.table_name().ends_with("widget"));
        let _ = [Column::CreatedAt, Column::UpdatedAt, Column::TenantId];

        let now = sea_orm::prelude::DateTimeUtc::default();
        let mut m = Model {
            id: 1,
            created_at: now,
            updated_at: now,
            tenant_id: "acme".to_string(),
        };
        assert_eq!(read_tenant_generic(&m), "acme");
        assert_eq!(read_tenant_dyn(&m), "acme");
        update_tenant_dyn(&mut m, "globex");
        assert_eq!(m.tenant_id(), "globex");

        let mut active: ActiveModel = m.into();
        stamp_active_tenant(&mut active, "initech");
        assert_eq!(active.tenant_id, sea_orm::ActiveValue::Set("initech".to_string()));
    }
}