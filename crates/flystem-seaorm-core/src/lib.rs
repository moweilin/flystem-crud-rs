//! SeaORM 实体的共享 trait、数据库配置与通用 CRUD 工具
//! （与 `flystem-seaorm-macros` 配对——proc-macro crate 不能导出普通 item）。

pub mod config;
#[cfg(feature = "crud")]
pub mod crud;

pub use config::DatabaseConfig;

/// 创建时间能力（对应 `created_at` 列）。
pub trait CreatedAt {
    /// 时间类型（如 sea_orm prelude 的 `DateTimeUtc`）
    type Time;
    /// 创建时间
    fn created_at(&self) -> Self::Time;
}

/// 创建人能力（对应 `created_by` 列）。
pub trait CreatedBy {
    /// 主体 ID 类型（如 `Uuid`）
    type Id;
    /// 创建人
    fn created_by(&self) -> Option<Self::Id>;
}

/// 更新时间能力（对应 `updated_at` 列）。
pub trait UpdatedAt {
    /// 时间类型（如 sea_orm prelude 的 `DateTimeUtc`）
    type Time;
    /// 更新时间
    fn updated_at(&self) -> Self::Time;
}

/// 更新人能力（对应 `updated_by` 列）。
pub trait UpdatedBy {
    /// 主体 ID 类型（如 `Uuid`）
    type Id;
    /// 更新人
    fn updated_by(&self) -> Option<Self::Id>;
}

/// 乐观锁版本能力（对应 `version` 列）。
pub trait Versioned {
    /// 乐观锁版本号
    fn version(&self) -> i32;
}

/// 完整基础实体能力：审计四列（创建/更新时间与人）+ 乐观锁版本。
/// 对应 `#[flystem_seaorm_macros::entity(extends(BaseEntity))]`。
pub trait BaseEntity:
    CreatedAt
    + CreatedBy
    + UpdatedAt<Time = <Self as CreatedAt>::Time>
    + UpdatedBy<Id = <Self as CreatedBy>::Id>
    + Versioned
{
}

impl<T> BaseEntity for T where
    T: CreatedAt
        + CreatedBy
        + UpdatedAt<Time = <T as CreatedAt>::Time>
        + UpdatedBy<Id = <T as CreatedBy>::Id>
        + Versioned
{
}

/// 多对多关联实体能力：创建审计两列（`created_at` + `created_by`）。
/// 对应 `#[flystem_seaorm_macros::entity(extends(LinkEntity))]`。
pub trait LinkEntity: CreatedAt + CreatedBy {}
impl<T> LinkEntity for T where T: CreatedAt + CreatedBy {}

/// 时间戳实体能力：`created_at` + `updated_at`。
/// 对应 `#[flystem_seaorm_macros::entity(extends(TimestampedEntity))]`。
pub trait TimestampedEntity: CreatedAt + UpdatedAt<Time = <Self as CreatedAt>::Time> {}
impl<T> TimestampedEntity for T where T: CreatedAt + UpdatedAt<Time = <T as CreatedAt>::Time> {}

/// 追加写实体能力：仅 `created_at`（日志/会话/已读记录等）。
/// 对应 `#[flystem_seaorm_macros::entity(extends(AppendEntity))]`。
pub trait AppendEntity: CreatedAt {}
impl<T> AppendEntity for T where T: CreatedAt {}
