pub mod file;
pub mod file_ref;

use sea_orm::{DatabaseConnection, DbErr, SchemaBuilder};

/// 将 `flystem-storage` 全部实体注册到 `SchemaBuilder`。
pub fn register_schema(builder: SchemaBuilder) -> SchemaBuilder {
    builder.register(file::Entity).register(file_ref::Entity)
}

/// Entity-First 幂等同步文件存储相关表结构。
pub async fn sync_schema(db: &DatabaseConnection) -> Result<(), DbErr> {
    register_schema(db.get_schema_builder()).sync(db).await
}
