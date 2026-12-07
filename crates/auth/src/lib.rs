//! 本地认证（argon2id + 强安全策略）+ OAuth2/OIDC 实体 + bootstrap。
//! auth 相关 SeaORM 实体见 [`entity`]（便于日后将 auth 模块抽离复用）。
pub mod entity;
pub mod soft_delete;
pub mod enabled;
pub mod display_name;
pub mod hierarchy;
pub mod policy;
pub use soft_delete::SoftDelete;
pub use enabled::Enabled;
pub use display_name::DisplayName;
pub use hierarchy::Hierarchy;
pub use policy::{AuthSecurityPolicy, validate_password};
pub use entity::{apply_schema, register_schema, sync_schema};
pub use seaorm_core::{BaseModel, CreatedAt, CreatedBy, UpdatedAt, UpdatedBy, Versioned};

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use password_hash::{SaltString, rand_core::OsRng};
use sea_orm::EntityName;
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

/// 幂等写入内置系统角色（admin / operator / viewer）。
pub async fn seed_builtin_roles(pool: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    let roles_tbl = entity::role::Entity.table_name();
    let sql = format!(
        "INSERT INTO {roles_tbl}(id, name, display_name, description, is_system, parent_id, permissions, enabled, deleted_at, created_at, updated_at, version) \
         VALUES($1,$2,$3,$4,true,$5,$6,true,0,now(),now(),1) \
         ON CONFLICT (name, deleted_at) DO UPDATE SET is_system = true, display_name = EXCLUDED.display_name"
    );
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
    for (name, display, desc, perms) in specs {
        sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
            .bind(Uuid::now_v7())
            .bind(name)
            .bind(display)
            .bind(desc)
            .bind(Uuid::nil())
            .bind(perms)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// 首次引导创建内置管理员账号（幂等；已存在则跳过）。
pub async fn bootstrap_admin(
    pool: &sqlx::PgPool,
    user: &str,
    pw: &str,
    force_change_pw: bool,
) -> Result<(), sqlx::Error> {
    let users_tbl = entity::user::Entity.table_name();
    let roles_tbl = entity::role::Entity.table_name();
    let user_roles_tbl = entity::user_role::Entity.table_name();

    let exists: (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM {users_tbl} WHERE username=$1 AND deleted_at=0"
    )))
    .bind(user)
    .fetch_one(pool)
    .await?;
    if exists.0 > 0 {
        return Ok(());
    }
    let hash = hash_password(pw).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    let uid = Uuid::now_v7();
    let ins_user = format!(
        "INSERT INTO {users_tbl}(id, username, display_name, password_hash, password_changed_at, must_change_password, source, failed_login_count, enabled, deleted_at, created_at, updated_at, version) \
         VALUES($1,$2,$2,$3,now(),$4,'local',0,true,0,now(),now(),1)"
    );
    sqlx::query(sqlx::AssertSqlSafe(ins_user))
        .bind(uid)
        .bind(user)
        .bind(&hash)
        .bind(force_change_pw)
        .execute(pool)
        .await?;

    let role: (Uuid,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM {roles_tbl} WHERE name='admin' AND deleted_at=0 LIMIT 1"
    )))
    .fetch_one(pool)
    .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {user_roles_tbl}(user_id, role_id, created_at) VALUES($1,$2,now()) ON CONFLICT DO NOTHING"
    )))
    .bind(uid)
    .bind(role.0)
    .execute(pool)
    .await?;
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
        fn assert_base<T: seaorm_core::BaseModel>() {}
        fn assert_link<T: seaorm_core::CreatedAt + seaorm_core::CreatedBy>() {}
        fn assert_perm<T: seaorm_core::CreatedAt + seaorm_core::UpdatedAt>() {}
        fn assert_append<T: seaorm_core::CreatedAt>() {}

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

        let schema = Schema::new(DbBackend::Postgres);
        let builder_dbg = format!("{:?}", crate::register_schema(Schema::new(DbBackend::Postgres).builder()));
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
            let prefixed = format!("{}{tbl}", env!("AUTH_TABLE_PREFIX"));
            assert!(builder_dbg.contains(&prefixed), "SchemaBuilder 缺少表 {prefixed}");
        }

        let user_sql = DbBackend::Postgres
            .build(&schema.create_table_from_entity(crate::entity::user::Entity))
            .to_string();
        assert!(user_sql.contains("CURRENT_TIMESTAMP"), "users 应带 CURRENT_TIMESTAMP 默认值: {user_sql}");

        let user_idx_sql: Vec<String> = schema
            .create_index_from_entity(crate::entity::user::Entity)
            .into_iter()
            .map(|s| DbBackend::Postgres.build(&s).to_string())
            .collect();
        assert!(
            user_idx_sql.iter().any(|s| s.contains("UNIQUE") && s.contains("username") && s.contains("deleted_at")),
            "users 应生成 username+deleted_at 组合唯一索引: {user_idx_sql:?}"
        );

        let role_idx_sql: Vec<String> = schema
            .create_index_from_entity(crate::entity::role::Entity)
            .into_iter()
            .map(|s| DbBackend::Postgres.build(&s).to_string())
            .collect();
        assert!(
            role_idx_sql.iter().any(|s| s.contains("UNIQUE") && s.contains("name") && s.contains("deleted_at")),
            "roles 应生成 name+deleted_at 组合唯一索引: {role_idx_sql:?}"
        );

        let ur_sql = DbBackend::Postgres
            .build(&schema.create_table_from_entity(crate::entity::user_role::Entity))
            .to_string();
        assert!(ur_sql.contains("FOREIGN KEY") && ur_sql.contains("ON DELETE CASCADE"), "user_roles 应带级联外键: {ur_sql}");

        let sess_sql = DbBackend::Postgres
            .build(&schema.create_table_from_entity(crate::entity::session::Entity))
            .to_string();
        assert!(sess_sql.contains("FOREIGN KEY") && sess_sql.contains("ON DELETE CASCADE"), "sessions 应带级联外键: {sess_sql}");

        let log_sql = DbBackend::Postgres
            .build(&schema.create_table_from_entity(crate::entity::login_log::Entity))
            .to_string();
        assert!(log_sql.contains("FOREIGN KEY") && log_sql.contains("ON DELETE SET NULL"), "login_logs 应带 ON DELETE SET NULL 外键: {log_sql}");
    }
}

#[cfg(test)]
mod prefix_attr_tests {
    use sea_orm::entity::prelude::*;
    use sea_orm::EntityName;

    #[seaorm_macros::base_model(skip(created_by, updated_by, version))]
    #[seaorm_macros::table_prefix(env = "AUTH_TABLE_PREFIX")]
    #[sea_orm::model]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "widget", schema_name = "myschema", comment = "测试表")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
    }

    impl ActiveModelBehavior for ActiveModel {}

    #[test]
    fn forwards_schema_and_comment() {
        assert_eq!(Entity.schema_name(), Some("myschema"));
        assert_eq!(Entity.comment(), Some("测试表"));
        assert!(Entity.table_name().ends_with("widget"));
        let _ = [Column::CreatedAt, Column::UpdatedAt];
    }
}