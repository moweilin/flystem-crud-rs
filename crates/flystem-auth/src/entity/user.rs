use sea_orm::entity::prelude::*;
use crate::{DisplayName, Enabled, SoftDelete};

/// 用户实体：本地账号（argon2id 口令哈希）与外部身份源账号统一抽象。
#[flystem_seaorm_macros::entity(extends(BaseEntity), prefix_env = "FLYSTEM_AUTH_TABLE_PREFIX")]
#[flystem_crud(domain = "auth_user", display_name = "用户", route = "/auth/users", perm = "sys:user")]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "users")]
pub struct Model {
    /// 主键（UUID）
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// 登录用户名。与 `deleted_at` 构成组合唯一索引（0=未删，软删置 Unix 时间戳，软删后用户名可复用）。
    #[sea_orm(unique_key = "username_deleted")]
    pub username: String,
    /// 手机号（可空，仅建普通索引；软删感知唯一性由应用层校验或迁移阶段独立索引保证）
    #[sea_orm(indexed)]
    pub phone: Option<String>,
    /// 邮箱（可空，仅建普通索引；软删感知唯一性由应用层校验或迁移阶段独立索引保证）
    #[sea_orm(indexed)]
    pub email: Option<String>,
    /// 显示名
    #[sea_orm(default_value = "")]
    pub display_name: String,
    /// 口令哈希（argon2id；外部源账号可空；禁止序列化输出）
    #[serde(skip_serializing)]
    pub password_hash: Option<String>,
    /// 口令最近修改时间（NULL=从未设置/需立即修改）。密码有效期 = 此值 + 全局策略，过期须强制改密
    pub password_changed_at: Option<DateTimeUtc>,
    /// 是否强制下次登录修改密码（管理员重置 / 首次登录 / 密码过期 置位）
    #[sea_orm(default_value = false)]
    pub must_change_password: bool,
    /// 账号来源：`local` 本地 / 外部身份源
    #[sea_orm(default_value = "local")]
    pub source: String,
    /// 连续登录失败次数（成功登录后清零；达阈值则锁定）
    #[sea_orm(default_value = 0)]
    pub failed_login_count: i32,
    /// 最近一次登录失败时间（NULL=无）。用于「短期」滑动窗口：超窗则重置计数
    pub failed_login_at: Option<DateTimeUtc>,
    /// 锁定截止时间（NULL=未锁定）。now < locked_until 时拒绝登录
    pub locked_until: Option<DateTimeUtc>,
    /// 最近一次成功登录时间（NULL=从未登录）
    pub last_login_at: Option<DateTimeUtc>,
    /// 最近一次成功登录来源 IP（可空；NULL=从未登录）
    pub last_login_ip: Option<String>,
    /// 是否启用（true=启用，false=停用；默认 true）
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    /// 软删除时间戳（Unix 秒，数字类型；默认 0=未删除，软删时置当前时间戳）
    #[sea_orm(default_value = 0, unique_key = "username_deleted")]
    pub deleted_at: i64,
    /// 用户会话
    #[sea_orm(has_many)]
    pub sessions: HasMany<super::session::Entity>,
    /// 登录日志
    #[sea_orm(has_many)]
    pub login_logs: HasMany<super::login_log::Entity>,
    /// 直接绑定角色（经 user_roles）
    #[sea_orm(has_many, via = "user_role")]
    pub roles: HasMany<super::role::Entity>,
    /// 所属用户组（经 user_groups）
    #[sea_orm(has_many, via = "user_group")]
    pub groups: HasMany<super::group::Entity>,
    /// 绑定的外部 OAuth2/OIDC 身份
    #[sea_orm(has_many)]
    pub oauth_identities: HasMany<super::oauth_identity::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}

impl DisplayName for Model {
    fn display_name(&self) -> &str { &self.display_name }
}

impl SoftDelete for Model {
    fn deleted_at(&self) -> i64 { self.deleted_at }
}

impl Enabled for Model {
    fn is_enabled(&self) -> bool { self.enabled }
}
