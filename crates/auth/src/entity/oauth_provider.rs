use sea_orm::entity::prelude::*;
use crate::{display_name::DisplayName, enabled::Enabled, soft_delete::SoftDelete};

/// OAuth2 / OIDC 外部身份提供方实体。
#[seaorm_macros::base_model]
#[seaorm_macros::table_prefix(env = "AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "oauth_providers")]
pub struct Model {
    /// 主键（UUID）
    #[sea_orm(primary_key, auto_increment = false, default_expr = "Expr::cust(\"uuidv7()\")")]
    pub id: Uuid,
    /// 提供方唯一标识码（如 `keycloak` / `wecom` / `github`）
    #[sea_orm(unique_key = "code_deleted")]
    pub code: String,
    /// 显示名
    #[sea_orm(default_value = "")]
    pub display_name: String,
    /// 类型：`oidc` / `oauth2`
    #[sea_orm(default_value = "oidc")]
    pub provider_type: String,
    /// OIDC Issuer URL（支持 .well-known/openid-configuration 发现）
    #[sea_orm(default_value = "")]
    pub issuer_url: String,
    /// 授权端点 URL
    #[sea_orm(default_value = "")]
    pub authorize_url: String,
    /// 令牌交换端点 URL
    #[sea_orm(default_value = "")]
    pub token_url: String,
    /// 用户信息端点 URL
    #[sea_orm(default_value = "")]
    pub userinfo_url: String,
    /// 客户端 ID
    pub client_id: String,
    /// 客户端密钥（AES-GCM 加密；禁止序列化输出）
    #[serde(skip_serializing)]
    #[sea_orm(default_value = "")]
    pub client_secret_enc: String,
    /// 请求权限范围
    #[sea_orm(default_value = "openid profile email")]
    pub scopes: String,
    /// 回调地址（留空则按 PUBLIC_BASE_URL 自动拼接）
    #[sea_orm(default_value = "")]
    pub redirect_uri: String,
    /// 首次登录默认授予角色名
    #[sea_orm(default_value = "viewer")]
    pub default_role: String,
    /// 外部组/角色 → 本地角色映射（jsonb 对象）
    #[sea_orm(column_type = "JsonBinary", default_expr = "Expr::cust(\"'{}'::jsonb\")")]
    pub role_mapping: Json,
    /// 首次登录是否自动创建本地用户
    #[sea_orm(default_value = true)]
    pub auto_create_user: bool,
    /// 是否启用
    #[sea_orm(default_value = true)]
    pub enabled: bool,
    /// 软删除时间戳（0=未删）
    #[sea_orm(default_value = 0, unique_key = "code_deleted")]
    pub deleted_at: i64,
    /// 绑定的外部身份列表
    #[sea_orm(has_many)]
    pub identities: HasMany<super::oauth_identity::Entity>,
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
