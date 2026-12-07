use sea_orm::entity::prelude::*;

/// 登录日志实体：记录每次登录尝试（成功/失败），用于审计、失败锁定窗口统计与异常检测。
/// 追加写、不软删；高量级可按月分区（迁移决定）。
#[seaorm_macros::base_model(skip(created_by, updated_at, updated_by, version))]
#[seaorm_macros::table_prefix(env = "AUTH_TABLE_PREFIX")]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "login_logs")]
pub struct Model {
    /// 主键（UUID，默认 uuidv7()）
    #[sea_orm(primary_key, auto_increment = false, default_expr = "Expr::cust(\"uuidv7()\")")]
    pub id: Uuid,
    /// 用户 ID（可空：用户名不存在/未识别时为 NULL；用户删除时置空）
    #[sea_orm(indexed)]
    pub user_id: Option<Uuid>,
    /// 尝试登录的用户名（即使无此用户也记录，供审计/爆破检测）
    #[sea_orm(indexed)]
    pub username: String,
    /// 认证方式（如 `local_password` / `oidc` / `totp`）
    #[sea_orm(default_value = "local_password")]
    pub auth_method: String,
    /// 外部身份源标识（本地登录为 NULL）
    pub provider: Option<String>,
    /// 登录成功关联的会话 ID（失败为 NULL）
    pub session_id: Option<String>,
    /// 是否登录成功
    pub success: bool,
    /// 失败原因（bad_password/locked/password_expired/unknown_user/disabled 等；成功为空串）
    #[sea_orm(default_value = "")]
    pub failure_reason: String,
    /// 来源 IP（可空）
    pub ip: Option<String>,
    /// User-Agent（可空）
    pub ua: Option<String>,
    /// 登录尝试时间（事件时间；与 base_model 注入的 created_at 入库时间区分）
    #[sea_orm(indexed, default_expr = "Expr::current_timestamp()")]
    pub try_at: DateTimeUtc,
    /// 关联用户（可空）
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "SetNull")]
    pub user: BelongsTo<Option<super::user::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}
