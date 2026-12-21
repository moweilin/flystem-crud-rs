//! 后台通用系统模块（数据字典 / 动态系统配置 / 操作审计 / 树形菜单 / 站内公告），
//! 通过 Cargo feature 按需裁剪，兼容 PostgreSQL / SQLite / MySQL。

pub mod cache;
pub mod config;
#[cfg(all(
    feature = "dict",
    feature = "setting",
    feature = "audit",
    feature = "menu",
    feature = "notice"
))]
pub mod crud {
    include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs"));
}
pub mod entity;
pub mod permissions;
pub mod service;

pub use config::SystemConfig;
pub use entity::{register_schema, sync_schema};
pub use permissions::{seed_builtin_permissions, BUILTIN_PERMISSIONS};
pub use service::SystemError;

#[cfg(test)]
mod tests {
    use sea_orm::{DbBackend, Schema};

    #[test]
    fn system_entities_generate_valid_multi_db_ddl() {
        for backend in [DbBackend::Postgres, DbBackend::Sqlite, DbBackend::MySql] {
            let schema = Schema::new(backend);
            #[cfg(feature = "dict")]
            {
                let dt = backend
                    .build(&schema.create_table_from_entity(crate::entity::dict_type::Entity))
                    .to_string();
                let di = backend
                    .build(&schema.create_table_from_entity(crate::entity::dict_item::Entity))
                    .to_string();
                assert!(dt.contains("CURRENT_TIMESTAMP"), "{backend:?}: {dt}");
                assert!(di.contains("CURRENT_TIMESTAMP"), "{backend:?}: {di}");
            }
            #[cfg(feature = "setting")]
            {
                let st = backend
                    .build(&schema.create_table_from_entity(crate::entity::setting::Entity))
                    .to_string();
                assert!(st.contains("CURRENT_TIMESTAMP"), "{backend:?}: {st}");
            }
            #[cfg(feature = "audit")]
            {
                let al = backend
                    .build(&schema.create_table_from_entity(crate::entity::audit_log::Entity))
                    .to_string();
                assert!(al.contains("CURRENT_TIMESTAMP"), "{backend:?}: {al}");
            }
            #[cfg(feature = "menu")]
            {
                let mn = backend
                    .build(&schema.create_table_from_entity(crate::entity::menu::Entity))
                    .to_string();
                assert!(mn.contains("CURRENT_TIMESTAMP"), "{backend:?}: {mn}");
            }
            #[cfg(feature = "notice")]
            {
                let nt = backend
                    .build(&schema.create_table_from_entity(crate::entity::notice::Entity))
                    .to_string();
                let nr = backend
                    .build(&schema.create_table_from_entity(crate::entity::notice_read::Entity))
                    .to_string();
                assert!(nt.contains("CURRENT_TIMESTAMP"), "{backend:?}: {nt}");
                assert!(
                    nr.contains("FOREIGN KEY") && nr.contains("ON DELETE CASCADE"),
                    "{backend:?}: {nr}"
                );
            }
        }
    }

    #[cfg(all(
        feature = "sqlite",
        feature = "dict",
        feature = "setting",
        feature = "audit",
        feature = "menu",
        feature = "notice"
    ))]
    #[tokio::test]
    async fn sqlite_end_to_end_system_modules() {
        use flystem_seaorm_core::crud::PageSpec;
        use sea_orm::Database;
        use uuid::Uuid;

        let db = Database::connect("sqlite::memory:").await.unwrap();
        flystem_auth::sync_schema(&db).await.unwrap();
        crate::sync_schema(&db).await.unwrap();
        crate::seed_builtin_permissions(&db).await.unwrap();
        crate::seed_builtin_permissions(&db).await.unwrap();

        // Dict
        let dt = crate::service::dict::create_type(
            &db,
            crate::service::dict::CreateDictTypeInput {
                code: "order_status".into(),
                name: "订单状态".into(),
                description: "春联订单状态".into(),
                enabled: Some(true),
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(dt.code, "order_status");
        crate::service::dict::create_item(
            &db,
            crate::service::dict::CreateDictItemInput {
                type_code: "order_status".into(),
                parent_id: None,
                label: "排队中".into(),
                value: "queued".into(),
                sort: 1,
                tag_color: Some("blue".into()),
                extra: None,
                is_default: true,
                enabled: Some(true),
            },
            None,
        )
        .await
        .unwrap();
        let items = crate::service::dict::list_items_by_type(&db, "order_status", true)
            .await
            .unwrap();
        assert_eq!(items.len(), 1);

        // Setting（含 AES-256-GCM 加密与列表脱敏）
        let crypto_key = Some("super-secret-master-key");
        let saved_secret = crate::service::setting::upsert(
            &db,
            "ai.api_key",
            crate::service::setting::UpsertSettingInput {
                group_key: Some("ai".into()),
                value: "sk-live-123456".into(),
                value_type: Some("string".into()),
                description: Some("LLM API Key".into()),
                is_public: Some(true), // 敏感项强制不公开
                is_secret: Some(true),
            },
            crypto_key,
            None,
        )
        .await
        .unwrap();
        assert_eq!(saved_secret.value, "******");
        assert!(!saved_secret.is_public);
        let raw = crate::service::setting::get_raw(&db, "ai.api_key", crypto_key)
            .await
            .unwrap();
        assert_eq!(raw.as_deref(), Some("sk-live-123456"));

        crate::service::setting::upsert(
            &db,
            "site.title",
            crate::service::setting::UpsertSettingInput {
                group_key: Some("site".into()),
                value: "Flystem 控制台".into(),
                value_type: Some("string".into()),
                description: None,
                is_public: Some(true),
                is_secret: Some(false),
            },
            crypto_key,
            None,
        )
        .await
        .unwrap();
        let pub_map = crate::service::setting::get_public_map(&db).await.unwrap();
        assert_eq!(pub_map.get("site.title").map(String::as_str), Some("Flystem 控制台"));
        assert!(!pub_map.contains_key("ai.api_key"));

        // Audit
        crate::service::audit::record(
            &db,
            crate::service::audit::AuditRecordInput {
                actor_id: None,
                actor_name: Some("admin".into()),
                action: "POST".into(),
                resource: "dict".into(),
                resource_id: None,
                method: "POST".into(),
                path: "/api/sys/dict/types".into(),
                status_code: 201,
                duration_ms: 12,
                ip: Some("127.0.0.1".into()),
                ua: None,
                detail: None,
            },
        )
        .await
        .unwrap();
        let logs = crate::service::audit::list_logs(&db, Default::default(), PageSpec::default())
            .await
            .unwrap();
        assert_eq!(logs.total, 1);

        // Menu tree
        let root = crate::service::menu::create_menu(
            &db,
            crate::service::menu::CreateMenuInput {
                parent_id: None,
                menu_type: Some("dir".into()),
                name: "系统管理".into(),
                path: Some("/sys".into()),
                component: None,
                icon: Some("settings".into()),
                permission_code: None,
                sort: 1,
                visible: Some(true),
                enabled: Some(true),
            },
            None,
        )
        .await
        .unwrap();
        crate::service::menu::create_menu(
            &db,
            crate::service::menu::CreateMenuInput {
                parent_id: Some(root.id),
                menu_type: Some("menu".into()),
                name: "字典管理".into(),
                path: Some("/sys/dict".into()),
                component: None,
                icon: None,
                permission_code: Some("sys:dict:read".into()),
                sort: 1,
                visible: Some(true),
                enabled: Some(true),
            },
            None,
        )
        .await
        .unwrap();
        let tree = crate::service::menu::list_user_menu_tree(&db, &["sys:dict:read".into()])
            .await
            .unwrap();
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].children.len(), 1);

        // Notice + read tracking
        let n = crate::service::notice::create_notice(
            &db,
            crate::service::notice::CreateNoticeInput {
                title: "系统维护".into(),
                content: "今晚升级".into(),
                notice_type: None,
                status: Some("published".into()),
            },
            None,
        )
        .await
        .unwrap();
        let uid = Uuid::now_v7();
        let before = crate::service::notice::list_for_user(&db, uid, PageSpec::default())
            .await
            .unwrap();
        assert!(!before.items[0].is_read);
        crate::service::notice::mark_read(&db, n.id, uid).await.unwrap();
        let after = crate::service::notice::list_for_user(&db, uid, PageSpec::default())
            .await
            .unwrap();
        assert!(after.items[0].is_read);
    }
}
