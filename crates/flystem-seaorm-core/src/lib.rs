//! SeaORM 实体的共享 trait/类型与数据库配置（与 `flystem-seaorm-macros` 配对——proc-macro crate 不能导出普通 item）。

pub mod config;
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

/// 完整基础模型能力：同时具备审计四列（创建/更新时间与人）+ 乐观锁版本。
/// 由 `#[seaorm_macros::base_model]`（未跳过任何字段时）自动通过 blanket impl 满足。
pub trait BaseModel:
    CreatedAt
    + CreatedBy
    + UpdatedAt<Time = <Self as CreatedAt>::Time>
    + UpdatedBy<Id = <Self as CreatedBy>::Id>
    + Versioned
{
}

impl<T> BaseModel for T where
    T: CreatedAt
        + CreatedBy
        + UpdatedAt<Time = <T as CreatedAt>::Time>
        + UpdatedBy<Id = <T as CreatedBy>::Id>
        + Versioned
{
}
