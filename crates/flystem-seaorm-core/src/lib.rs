//! SeaORM 实体的共享 trait、数据库配置与通用 CRUD 工具
//! （与 `flystem-seaorm-macros` 配对——proc-macro crate 不能导出普通 item）。

pub mod config;
#[cfg(feature = "crud")]
pub mod crud;
#[cfg(feature = "crud")]
pub mod query;

pub use config::DatabaseConfig;

/// 创建时间能力（对应 `created_at` 列）。
pub trait CreatedAt {
    type Time;
    fn created_at(&self) -> Self::Time;
}

/// 创建人能力（对应 `created_by` 列）。
pub trait CreatedBy {
    type Id;
    fn created_by(&self) -> Option<Self::Id>;
}

/// 更新时间能力（对应 `updated_at` 列）。
pub trait UpdatedAt {
    type Time;
    fn updated_at(&self) -> Self::Time;
}

/// 更新人能力（对应 `updated_by` 列）。
pub trait UpdatedBy {
    type Id;
    fn updated_by(&self) -> Option<Self::Id>;
}

/// 乐观锁版本能力（对应 `version` 列）。
pub trait Versioned {
    fn version(&self) -> i32;
}

/// 软删除能力（对应 `deleted_at: i64` 列；`0` 表示未删除，非 `0` 为软删 Unix 秒时间戳）。
pub trait SoftDelete {
    fn deleted_at(&self) -> i64;
    fn is_deleted(&self) -> bool {
        self.deleted_at() != 0
    }
}

/// 启用/停用能力（对应 `enabled: bool` 列）。
pub trait Enabled {
    fn is_enabled(&self) -> bool;
}

/// 人类可读显示名能力（对应 `display_name: String` 列）。
pub trait DisplayName {
    fn display_name(&self) -> &str;
}

/// 树形父子层级能力（对应 `parent_id` 列，使用哨兵 `ROOT` 标识根节点）。
pub trait Hierarchy {
    type Id: Copy + PartialEq;
    const ROOT: Self::Id;
    fn parent_id(&self) -> Self::Id;
    fn is_root(&self) -> bool {
        self.parent_id() == Self::ROOT
    }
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

/// 配套 `BaseEntity` 的 `ActiveModel` 审计打标能力（由 `#[entity(extends(BaseEntity))]` 自动实现）。
pub trait BaseEntityActive {
    type Time;
    type Id;
    /// 创建时一键填充 `created_at` / `created_by` / `updated_at` / `updated_by` / `version = 1`。
    fn stamp_create(&mut self, now: Self::Time, actor: Option<Self::Id>);
    /// 更新时一键填充 `updated_at` / `updated_by` / `version = current_version + 1`。
    fn stamp_update(&mut self, now: Self::Time, actor: Option<Self::Id>, current_version: i32);
}

/// 多对多关联实体能力：创建审计两列（`created_at` + `created_by`）。
/// 对应 `#[flystem_seaorm_macros::entity(extends(LinkEntity))]`。
pub trait LinkEntity: CreatedAt + CreatedBy {}
impl<T> LinkEntity for T where T: CreatedAt + CreatedBy {}

/// 配套 `LinkEntity` 的 `ActiveModel` 审计打标能力。
pub trait LinkEntityActive {
    type Time;
    type Id;
    fn stamp_link(&mut self, now: Self::Time, actor: Option<Self::Id>);
}

/// 时间戳实体能力：`created_at` + `updated_at`。
/// 对应 `#[flystem_seaorm_macros::entity(extends(TimestampedEntity))]`。
pub trait TimestampedEntity: CreatedAt + UpdatedAt<Time = <Self as CreatedAt>::Time> {}
impl<T> TimestampedEntity for T where T: CreatedAt + UpdatedAt<Time = <T as CreatedAt>::Time> {}

/// 追加写实体能力：仅 `created_at`（日志/会话/已读记录等）。
/// 对应 `#[flystem_seaorm_macros::entity(extends(AppendEntity))]`。
pub trait AppendEntity: CreatedAt {}
impl<T> AppendEntity for T where T: CreatedAt {}
