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

/// 启动期幂等预置 `flystem-auth` 演示账号与角色：
/// - 管理员：`admin` / `Flystem@2026!`（内置 `admin` 角色，权限 `*`）
/// - 只读用户：`reader` / `BookView@2026!`（自定义 `book_reader` 角色，仅 `demo:book:read`）
async fn seed_demo_auth(db: DatabaseConnection) -> Result<(), Box<dyn std::error::Error>> {
    // 1. 幂等初始化内置角色（admin / operator / viewer）与管理员账号
    flystem_auth::seed_builtin_roles(&db).await?;
    flystem_auth::bootstrap_admin(&db, "admin", "Flystem@2026!", false).await?;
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

    tracing::info!("  Demo accounts    : admin / Flystem@2026! (all perms), reader / BookView@2026! (demo:book:read)");
    Ok(())
}
