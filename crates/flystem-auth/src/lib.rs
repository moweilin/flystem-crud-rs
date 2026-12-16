//! 本地认证（argon2id + 强安全策略）+ OAuth2/OIDC 实体 + bootstrap。
//! auth 相关 SeaORM 实体见 [`entity`]（便于日后将 auth 模块抽离复用）。
pub mod entity;
pub mod soft_delete;
pub mod enabled;
pub mod display_name;
pub mod hierarchy;
pub mod config;
pub mod policy;
pub mod service;
pub use config::AuthConfig;
pub use soft_delete::SoftDelete;
pub use enabled::Enabled;
pub use display_name::DisplayName;
pub use hierarchy::Hierarchy;
pub use policy::{AuthSecurityPolicy, validate_password};
pub use service::{AuthError, AuthUser, CreateUserInput, LoginResponse};
pub use entity::{apply_schema, register_schema, sync_schema};
pub use flystem_seaorm_core::{
    AppendEntity, BaseEntity, CreatedAt, CreatedBy, LinkEntity, TimestampedEntity, UpdatedAt,
    UpdatedBy, Versioned,
};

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