#[cfg(feature = "audit")]
pub mod audit_log;
#[cfg(feature = "dict")]
pub mod dict_item;
#[cfg(feature = "dict")]
pub mod dict_type;
#[cfg(feature = "menu")]
pub mod menu;
#[cfg(feature = "notice")]
pub mod notice;
#[cfg(feature = "notice")]
pub mod notice_read;
#[cfg(feature = "setting")]
pub mod setting;

use sea_orm::{DatabaseConnection, DbErr, SchemaBuilder};

/// 将当前启用的 `flystem-system` 实体注册到 `SchemaBuilder`。
pub fn register_schema(mut builder: SchemaBuilder) -> SchemaBuilder {
    #[cfg(feature = "dict")]
    {
        builder = builder
            .register(dict_type::Entity)
            .register(dict_item::Entity);
    }
    #[cfg(feature = "setting")]
    {
        builder = builder.register(setting::Entity);
    }
    #[cfg(feature = "audit")]
    {
        builder = builder.register(audit_log::Entity);
    }
    #[cfg(feature = "menu")]
    {
        builder = builder.register(menu::Entity);
    }
    #[cfg(feature = "notice")]
    {
        builder = builder
            .register(notice::Entity)
            .register(notice_read::Entity);
    }
    builder
}

/// Entity-First 幂等同步 `flystem-system` 全部已启用表结构。
pub async fn sync_schema(db: &DatabaseConnection) -> Result<(), DbErr> {
    register_schema(db.get_schema_builder()).sync(db).await
}
