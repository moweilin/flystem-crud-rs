//! SeaORM 实体的共享 trait、数据库配置与通用 CRUD 工具
//! （与 `flystem-seaorm-macros` 配对——proc-macro crate 不能导出普通 item）。

pub mod config;
pub mod permission;
#[cfg(feature = "crud")]
pub mod crud;
#[cfg(feature = "crud")]
pub mod query;

pub use config::DatabaseConfig;
pub use permission::{ForwardedPrincipal, matches_permission};

#[cfg(all(feature = "user-id-i64", feature = "user-id-string"))]
compile_error!("features `user-id-i64` and `user-id-string` are mutually exclusive");

#[cfg(all(feature = "tenant-id-i64", feature = "tenant-id-string"))]
compile_error!("features `tenant-id-i64` and `tenant-id-string` are mutually exclusive");

/// 编译期统一配置的用户 ID 强类型（默认 `uuid::Uuid`，可通过 `user-id-i64` / `user-id-string` 切换）。
#[cfg(feature = "user-id-i64")]
pub type UserId = i64;
#[cfg(feature = "user-id-string")]
pub type UserId = String;
#[cfg(all(
    feature = "crud",
    not(any(feature = "user-id-i64", feature = "user-id-string"))
))]
pub type UserId = ::uuid::Uuid;

/// 编译期统一配置的租户 ID 强类型（默认 `uuid::Uuid`，可通过 `tenant-id-i64` / `tenant-id-string` 切换）。
#[cfg(feature = "tenant-id-i64")]
pub type TenantId = i64;
#[cfg(feature = "tenant-id-string")]
pub type TenantId = String;
#[cfg(all(
    feature = "crud",
    not(any(feature = "tenant-id-i64", feature = "tenant-id-string"))
))]
pub type TenantId = ::uuid::Uuid;

/// 将字符串解析为当前编译期配置的 [`UserId`]。
#[cfg(any(feature = "crud", feature = "user-id-i64", feature = "user-id-string"))]
pub fn parse_user_id(raw: &str) -> Option<UserId> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    #[cfg(feature = "user-id-i64")]
    {
        trimmed.parse::<i64>().ok()
    }
    #[cfg(feature = "user-id-string")]
    {
        Some(trimmed.to_string())
    }
    #[cfg(not(any(feature = "user-id-i64", feature = "user-id-string")))]
    {
        ::uuid::Uuid::parse_str(trimmed).ok()
    }
}

/// 将字符串解析为当前编译期配置的 [`TenantId`]。
#[cfg(any(feature = "crud", feature = "tenant-id-i64", feature = "tenant-id-string"))]
pub fn parse_tenant_id(raw: &str) -> Option<TenantId> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    #[cfg(feature = "tenant-id-i64")]
    {
        trimmed.parse::<i64>().ok()
    }
    #[cfg(feature = "tenant-id-string")]
    {
        Some(trimmed.to_string())
    }
    #[cfg(not(any(feature = "tenant-id-i64", feature = "tenant-id-string")))]
    {
        ::uuid::Uuid::parse_str(trimmed).ok()
    }
}

/// 将 `uuid::Uuid`（如 `flystem-auth` 的用户 ID）转换为当前编译期配置的 [`UserId`]。
#[cfg(feature = "crud")]
pub fn user_id_from_uuid(id: ::uuid::Uuid) -> Option<UserId> {
    #[cfg(feature = "user-id-i64")]
    {
        let _ = id;
        None
    }
    #[cfg(feature = "user-id-string")]
    {
        Some(id.to_string())
    }
    #[cfg(not(any(feature = "user-id-i64", feature = "user-id-string")))]
    {
        Some(id)
    }
}

/// 多租户隔离能力（对应 `tenant_id` 列）。
pub trait TenantScoped {
    type Id;
    fn tenant_id(&self) -> Option<Self::Id>;
}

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

/// 人类可读显示名能力（对应 `display_name: String` 或 `name` / `title` 等列）。
pub trait DisplayName {
    /// 可选：显式声明 `display_name()` 对应的数据库列名（如 `Some("name")` / `Some("title")`）。
    /// 提供后（或由 `flystem-codegen` 从 `&self.<field>` 自动推导），`included` 关联摘要与
    /// `find_summaries_by_ids` 将下推窄列 `SELECT id, <col>[, <extra_cols>]` 投影，避免拉取无关字段。
    const DISPLAY_NAME_COLUMN: Option<&'static str> = None;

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
