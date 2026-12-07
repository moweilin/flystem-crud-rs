use sea_orm::entity::prelude::*;

/// OAuth2 / OIDC 外部身份绑定实体：`(provider_id, subject)` 唯一映射到本地用户。
#[seaorm_macros::base_model(skip(created_by, updated_by, version))]
#[seaorm_macros::table_prefix(env = "AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "oauth_identities")]
pub struct Model {
    /// 主键（UUID）
    #[sea_orm(primary_key, auto_increment = false, default_expr = "Expr::cust(\"uuidv7()\")")]
    pub id: Uuid,
    /// 关联本地用户 ID（FK users 级联删除）
    #[sea_orm(indexed)]
    pub user_id: Uuid,
    /// 关联提供方 ID（FK oauth_providers 级联删除）
    #[sea_orm(indexed, unique_key = "provider_subject")]
    pub provider_id: Uuid,
    /// 外部身份唯一 subject
    #[sea_orm(unique_key = "provider_subject")]
    pub subject: String,
    /// 外部用户名（可空）
    pub username: Option<String>,
    /// 外部邮箱（可空）
    pub email: Option<String>,
    /// 访问令牌密文（AES-GCM；禁止序列化输出）
    #[serde(skip_serializing)]
    pub access_token_enc: Option<String>,
    /// 刷新令牌密文（AES-GCM；禁止序列化输出）
    #[serde(skip_serializing)]
    pub refresh_token_enc: Option<String>,
    /// 令牌过期时间（可空）
    pub expires_at: Option<DateTimeUtc>,
    /// 原始 userinfo/claims（jsonb，可空）
    #[sea_orm(column_type = "JsonBinary")]
    pub raw_profile: Option<Json>,
    /// 关联本地用户
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    /// 关联提供方
    #[sea_orm(belongs_to, from = "provider_id", to = "id", on_delete = "Cascade")]
    pub provider: BelongsTo<super::oauth_provider::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
