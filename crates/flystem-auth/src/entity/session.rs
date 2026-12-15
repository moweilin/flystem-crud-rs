use sea_orm::entity::prelude::*;

/// 会话实体：服务端会话令牌哈希（text 主键），含滑动/绝对过期与审计信息。
/// 热路径（PgSession 读写）走裸 sqlx，此实体供类型安全 CRUD。
#[flystem_seaorm_macros::base_model(skip(created_by, updated_at, updated_by, version))]
#[flystem_seaorm_macros::table_prefix(env = "FLYSTEM_AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "sessions")]
pub struct Model {
    /// 会话令牌哈希（text 主键，如 SHA-256 hex；应用侧对原始令牌做哈希后入库，绝不存明文令牌）
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// 所属用户 ID（FK users 级联删除）
    #[sea_orm(indexed)]
    pub user_id: Uuid,
    /// 滑动过期时间（每次访问续期）
    pub expires_at: DateTimeUtc,
    /// 绝对过期时间（不可续期上限）
    pub absolute_expires_at: DateTimeUtc,
    /// 最近访问时间
    #[sea_orm(default_expr = "Expr::current_timestamp()")]
    pub last_seen_at: DateTimeUtc,
    /// 客户端 IP（可空）
    pub ip: Option<String>,
    /// User-Agent（可空）
    pub ua: Option<String>,
    /// 所属用户
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
