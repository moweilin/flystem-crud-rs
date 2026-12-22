// 复用共享领域库 `flystem-example-catalog`（内含 `book` 实体及 `perm = "demo:book"` RBAC 校验）
extern crate flystem_example_catalog;

use chrono::Utc;
use flystem_auth::{AuthSecurityPolicy, CreateUserInput};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    flystem_axum::FlystemApp::from_config()?
        .with_init(seed_demo_auth)
        .run()
        .await
}

/// 启动期幂等预置业务演示角色与只读账号（内置角色与初始管理员已由 `FlystemApp` 根据 `config.toml [auth]` 自动引导）：
/// - 管理员：`admin` / `Flystem@2026!`（来自 `config.toml`）
/// - 只读用户：`reader` / `BookView@2026!`（自定义 `book_reader` 角色，仅 `demo:book:read`）
async fn seed_demo_auth(db: DatabaseConnection) -> Result<(), Box<dyn std::error::Error>> {
    // 1. 获取由 FlystemApp 自动引导的管理员 ID
    let admin_id = flystem_auth::entity::user::Entity::find()
        .filter(flystem_auth::entity::user::Column::Username.eq("admin"))
        .filter(flystem_auth::entity::user::Column::DeletedAt.eq(0_i64))
        .one(&db)
        .await?
        .map(|u| u.id)
        .unwrap_or_else(Uuid::nil);

    // 2. 幂等创建仅具备 `demo:book:read` 权限的 `book_reader` 角色
    let reader_role_exists = flystem_auth::entity::role::Entity::find()
        .filter(flystem_auth::entity::role::Column::Name.eq("book_reader"))
        .filter(flystem_auth::entity::role::Column::DeletedAt.eq(0_i64))
        .one(&db)
        .await?;
    if reader_role_exists.is_none() {
        let now = Utc::now();
        flystem_auth::entity::role::ActiveModel {
            id: Set(Uuid::now_v7()),
            name: Set("book_reader".to_string()),
            display_name: Set("图书只读员".to_string()),
            description: Set("仅允许查询图书，禁止增删改".to_string()),
            is_system: Set(false),
            parent_id: Set(Uuid::nil()),
            permissions: Set(serde_json::json!(["demo:book:read"])),
            enabled: Set(true),
            deleted_at: Set(0),
            created_at: Set(now),
            created_by: Set(Some(admin_id)),
            updated_at: Set(now),
            updated_by: Set(Some(admin_id)),
            version: Set(1),
        }
        .insert(&db)
        .await?;
    }

    // 3. 幂等创建只读演示账号 `reader`
    let reader_exists = flystem_auth::entity::user::Entity::find()
        .filter(flystem_auth::entity::user::Column::Username.eq("reader"))
        .filter(flystem_auth::entity::user::Column::DeletedAt.eq(0_i64))
        .one(&db)
        .await?;
    if reader_exists.is_none() {
        let policy = AuthSecurityPolicy::default();
        flystem_auth::service::create_user(
            &db,
            &policy,
            admin_id,
            CreateUserInput {
                username: "reader".to_string(),
                password: "BookView@2026!".to_string(),
                display_name: Some("只读读者".to_string()),
                email: Some("reader@example.com".to_string()),
                phone: None,
                roles: vec!["book_reader".to_string()],
            },
        )
        .await?;
    }

    // 4. 幂等预置演示频道板块、分类与图书数据（构成 book -> category -> section 3 级关联链），
    //    方便直接在 Swagger /api/_docs 体验多跳条件查询与关联摘要携带
    let cat_count = flystem_example_catalog::entity::category::Entity::find()
        .all(&db)
        .await?
        .len();
    if cat_count == 0 {
        let now = Utc::now();
        let sec_eng_id = Uuid::now_v7();
        let sec_arch_id = Uuid::now_v7();
        let cat_rust_id = Uuid::now_v7();
        let cat_arch_id = Uuid::now_v7();

        for (id, code, name, desc, sort) in [
            (sec_eng_id, "engineering", "工程与技术", "编程语言与系统工程实践", 1),
            (sec_arch_id, "architecture", "架构与数据", "分布式架构、领域建模与数据存储", 2),
        ] {
            flystem_example_catalog::entity::section::ActiveModel {
                id: Set(id),
                code: Set(code.to_string()),
                name: Set(name.to_string()),
                description: Set(Some(desc.to_string())),
                sort: Set(sort),
                enabled: Set(true),
                deleted_at: Set(0),
                created_at: Set(now),
                created_by: Set(Some(admin_id)),
                updated_at: Set(now),
                updated_by: Set(Some(admin_id)),
                version: Set(1),
            }
            .insert(&db)
            .await?;
        }

        for (id, section_id, code, name, desc, sort) in [
            (cat_rust_id, Some(sec_eng_id), "rust", "Rust 与系统编程", "Rust、并发与底层系统开发", 1),
            (cat_arch_id, Some(sec_arch_id), "arch", "软件架构与数据库", "分布式、领域建模与存储引擎", 2),
        ] {
            flystem_example_catalog::entity::category::ActiveModel {
                id: Set(id),
                section_id: Set(section_id),
                code: Set(code.to_string()),
                name: Set(name.to_string()),
                description: Set(Some(desc.to_string())),
                sort: Set(sort),
                enabled: Set(true),
                deleted_at: Set(0),
                created_at: Set(now),
                created_by: Set(Some(admin_id)),
                updated_at: Set(now),
                updated_by: Set(Some(admin_id)),
                version: Set(1),
            }
            .insert(&db)
            .await?;
        }

        for (cid, title, author, price, enabled) in [
            (Some(cat_rust_id), "Rust 编程之道", "张汉东", 99.0, true),
            (Some(cat_rust_id), "Rust for Rustaceans", "Jon Gjengset", 128.5, true),
            (Some(cat_arch_id), "数据密集型应用系统设计", "Martin Kleppmann", 139.0, true),
            (Some(cat_arch_id), "领域驱动设计", "Eric Evans", 88.0, false),
        ] {
            flystem_example_catalog::entity::book::ActiveModel {
                id: Set(Uuid::now_v7()),
                category_id: Set(cid),
                title: Set(title.to_string()),
                author: Set(author.to_string()),
                price: Set(price),
                enabled: Set(enabled),
                deleted_at: Set(0),
                created_at: Set(now),
                created_by: Set(Some(admin_id)),
                updated_at: Set(now),
                updated_by: Set(Some(admin_id)),
                version: Set(1),
            }
            .insert(&db)
            .await?;
        }
    }

    tracing::info!("  Demo accounts    : admin / Flystem@2026! (all perms), reader / BookView@2026! (demo:book:read)");
    Ok(())
}
