//! auth 相关 SeaORM 实体：用户/角色/组/关联/会话/权限点/登录日志（纯认证/RBAC，便于抽离复用）。
//! 权限扁平化：用户直接角色（user_role） ∪ 所属组角色（user_group → group_role）。
//! 与业务强相关的 node_scopes（绑定业务树 nodes）置于 domain::entity。
pub mod user;
pub mod role;
pub mod user_role;
pub mod group;
pub mod user_group;
pub mod group_role;
pub mod session;
pub mod permission;
pub mod login_log;
pub mod oauth_provider;
pub mod oauth_identity;

use sea_orm::{DatabaseConnection, DbErr, SchemaBuilder};

/// 将 `auth` 全部 11 个实体注册到 `SchemaBuilder`，供 Entity-First 建表与增量同步。
pub fn register_schema(builder: SchemaBuilder) -> SchemaBuilder {
    builder
        .register(user::Entity)
        .register(role::Entity)
        .register(group::Entity)
        .register(user_role::Entity)
        .register(user_group::Entity)
        .register(group_role::Entity)
        .register(session::Entity)
        .register(permission::Entity)
        .register(login_log::Entity)
        .register(oauth_provider::Entity)
        .register(oauth_identity::Entity)
}

/// Entity-First 幂等同步 auth 表结构、约束、索引与外键（只增不删列/表）。
pub async fn sync_schema(db: &DatabaseConnection) -> Result<(), DbErr> {
    register_schema(db.get_schema_builder()).sync(db).await
}

/// Entity-First 首次建表（创建 auth 全部表、索引与外键；表已存在时报错）。
pub async fn apply_schema(db: &DatabaseConnection) -> Result<(), DbErr> {
    register_schema(db.get_schema_builder()).apply(db).await
}
