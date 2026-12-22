//! FFI JSON 协议与 SeaORM `Value` ↔ JSON 双向类型化编解码。

use std::collections::BTreeMap;

use base64::Engine as _;
use flystem_seaorm_core::crud::CrudError;
pub use flystem_seaorm_core::{UserId, TenantId};
use sea_orm::Value;
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

fn deserialize_opt_user_id<'de, D>(deserializer: D) -> Result<Option<UserId>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(v) = val else {
        return Ok(None);
    };
    match v {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => Ok(flystem_seaorm_core::parse_user_id(&s)),
        serde_json::Value::Number(n) => Ok(flystem_seaorm_core::parse_user_id(&n.to_string())),
        _ => Ok(None),
    }
}

fn deserialize_opt_tenant_id<'de, D>(deserializer: D) -> Result<Option<TenantId>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(v) = val else {
        return Ok(None);
    };
    match v {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => Ok(flystem_seaorm_core::parse_tenant_id(&s)),
        serde_json::Value::Number(n) => Ok(flystem_seaorm_core::parse_tenant_id(&n.to_string())),
        _ => Ok(None),
    }
}

/// Java / 宿主侧传入的当前用户与权限上下文（随 [`FfiRequest`] 单次 Downcall 透传，零额外 FFI 往返）。
///
/// `user_id` 与 `tenant_id` 均为强类型（随 `flystem-seaorm-core` 的 `user-id-*` / `tenant-id-*`
/// 编译期特性自动切换为 `Uuid` / `i64` / `String`），与数据库实体审计列完全一致：
/// - `auth_required = false` 时默认放行；
/// - `auth_required = true` 时，若 `user_id` 与 `username` 均为空返回 `UNAUTHORIZED`，缺少权限码返回 `FORBIDDEN`；
/// - `is_admin = true` 或权限集合包含 `*` / `<prefix>:*` 自动放行。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FfiAuthContext {
    /// 是否强制要求认证与权限校验（默认 `false`，兼容未启用认证的本地调试/单测）
    #[serde(default)]
    pub auth_required: bool,
    /// 当前登录用户强类型 ID（随 `user-id-*` feature 为 `Uuid` / `i64` / `String`）
    #[serde(default, deserialize_with = "deserialize_opt_user_id")]
    pub user_id: Option<UserId>,
    /// 可选用户名（用于日志、业务 Hooks 及未配置自定义 `userId` 时的登录态识别）
    #[serde(default)]
    pub username: Option<String>,
    /// 可选租户强类型 ID（随 `tenant-id-*` feature 为 `Uuid` / `i64` / `String`）
    #[serde(default, deserialize_with = "deserialize_opt_tenant_id")]
    pub tenant_id: Option<TenantId>,
    /// 是否超级管理员（自动放行权限校验，且 `QueryMeta::for_role(true)` 返回租户字段）
    #[serde(default)]
    pub is_admin: bool,
    /// 角色列表
    #[serde(default)]
    pub roles: Vec<String>,
    /// 权限码列表（如 `["demo:book:read", "demo:book:write"]`、`["demo:book:*"]` 或 `["*"]`）
    #[serde(default)]
    pub permissions: Vec<String>,
}

impl FfiAuthContext {
    /// 当前上下文是否已识别登录主体（`user_id` 或 `username` 非空）。
    pub fn is_authenticated(&self) -> bool {
        self.user_id.is_some()
            || self.username.as_deref().is_some_and(|s| !s.trim().is_empty())
    }

    /// 判断当前用户是否具备指定权限码（统一委托 `flystem_seaorm_core::permission`，支持 `*` / `<prefix>:*` / 中间段通配）。
    pub fn has_permission(&self, perm: &str) -> bool {
        if !self.auth_required {
            return true;
        }
        if !self.is_authenticated() {
            return false;
        }
        flystem_seaorm_core::permission::has_permission(
            self.is_admin,
            &self.roles,
            &self.permissions,
            perm,
        )
    }

    /// 转换为 `flystem_seaorm_core::ForwardedPrincipal` 注入 Axum `Request::extensions()`，
    /// 使 `flystem-axum` 的 `#[require_permission]` / `CrudAuth` / `CurrentUser` 在模式 2 下无缝复用同一套校验。
    pub fn to_forwarded_principal(&self) -> flystem_seaorm_core::ForwardedPrincipal {
        flystem_seaorm_core::ForwardedPrincipal {
            auth_required: self.auth_required,
            user_id: self.user_id.as_ref().map(ToString::to_string),
            username: self.username.clone(),
            tenant_id: self.tenant_id.as_ref().map(ToString::to_string),
            is_admin: self.is_admin,
            roles: self.roles.clone(),
            permissions: self.permissions.clone(),
        }
    }

    /// 断言当前用户具备指定权限码，否则返回 `CrudError::Unauthorized` 或 `CrudError::Forbidden`。
    pub fn require_permission(&self, perm: &str) -> Result<(), CrudError> {
        if !self.auth_required {
            return Ok(());
        }
        if !self.is_authenticated() {
            return Err(CrudError::unauthorized("缺少登录用户信息或会话已过期"));
        }
        if self.has_permission(perm) {
            Ok(())
        } else {
            Err(CrudError::forbidden(format!("缺少权限 `{perm}`")))
        }
    }
}

/// 统一 FFI CRUD 调用请求信封。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FfiRequest {
    /// 实体模块名（与生成的 `pub mod <entity>` 一致）
    pub entity: String,
    /// 操作名：`list` | `page` | `list_query` | `count` | `exists` | `meta` | `get` | `create` | `update` | `delete`
    pub action: String,
    /// 可选操作人强类型 ID（用于审计字段 `created_by` / `updated_by`；未显式传入时自动回退至 `auth.user_id`）
    #[serde(default, deserialize_with = "deserialize_opt_user_id")]
    pub actor_id: Option<UserId>,
    /// 可选宿主侧用户与权限上下文（Java `FlystemFfiUserProvider` 自动注入）
    #[serde(default)]
    pub auth: Option<FfiAuthContext>,
    /// 操作参数载荷（JSON 对象）
    #[serde(default)]
    pub payload: serde_json::Value,
}

impl FfiRequest {
    /// 获取最终生效的操作人强类型 ID（优先 `actor_id`，回退 `auth.user_id`）。
    pub fn effective_actor_id(&self) -> Option<UserId> {
        self.actor_id
            .clone()
            .or_else(|| self.auth.as_ref().and_then(|a| a.user_id.clone()))
    }

    /// 当前请求是否以管理员身份执行（未提供 `auth` 或 `auth_required = false` 时默认为 `false`）。
    pub fn is_admin(&self) -> bool {
        self.auth
            .as_ref()
            .is_some_and(|a| a.is_admin || a.roles.iter().any(|r| r == "admin"))
    }

    /// 校验当前请求是否具备指定权限码（未提供 `auth` 时默认放行，保持向后兼容）。
    pub fn require_permission(&self, perm: &str) -> Result<(), CrudError> {
        match &self.auth {
            Some(auth) => auth.require_permission(perm),
            None => Ok(()),
        }
    }
}

/// 统一 FFI CRUD 响应信封。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FfiResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl FfiResponse {
    pub fn ok(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            data: Some(data),
            code: None,
            message: None,
        }
    }

    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: None,
            code: Some(code.into()),
            message: Some(message.into()),
        }
    }

    pub fn from_crud_error(err: CrudError) -> Self {
        Self::err(err.code(), err.to_string())
    }
}

/// Rust → Java JDBC SQL 回调请求。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlProxyRequest {
    /// `query` | `execute` | `ping` | `begin` | `commit` | `rollback`
    pub op: String,
    #[serde(default)]
    pub sql: String,
    #[serde(default)]
    pub values: Vec<TypedValue>,
}

/// Java JDBC → Rust SQL 回调响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlProxyResponse {
    pub ok: bool,
    #[serde(default)]
    pub rows: Option<Vec<BTreeMap<String, TypedValue>>>,
    #[serde(default)]
    pub rows_affected: Option<u64>,
    #[serde(default)]
    pub last_insert_id: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

/// 跨 FFI 边界保留 SQL 精确类型的值表示。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum TypedValue {
    Null,
    Bool(bool),
    I32(i32),
    I64(i64),
    U64(u64),
    F64(f64),
    String(String),
    Bytes(String),
    Uuid(String),
    DateTimeUtc(String),
    DateTimeNaive(String),
    Date(String),
    Time(String),
    Json(serde_json::Value),
}

impl TypedValue {
    /// 将 SeaORM `Value` 编码为 `TypedValue` 传给 Java JDBC `PreparedStatement`。
    pub fn from_sea_value(val: &Value) -> Self {
        match val {
            Value::Bool(Some(v)) => Self::Bool(*v),
            Value::TinyInt(Some(v)) => Self::I32(*v as i32),
            Value::SmallInt(Some(v)) => Self::I32(*v as i32),
            Value::Int(Some(v)) => Self::I32(*v),
            Value::BigInt(Some(v)) => Self::I64(*v),
            Value::TinyUnsigned(Some(v)) => Self::U64(*v as u64),
            Value::SmallUnsigned(Some(v)) => Self::U64(*v as u64),
            Value::Unsigned(Some(v)) => Self::U64(*v as u64),
            Value::BigUnsigned(Some(v)) => Self::U64(*v),
            Value::Float(Some(v)) => Self::F64(*v as f64),
            Value::Double(Some(v)) => Self::F64(*v),
            Value::String(Some(v)) => Self::String(v.clone()),
            Value::Char(Some(v)) => Self::String(v.to_string()),
            Value::Bytes(Some(v)) => {
                Self::Bytes(base64::engine::general_purpose::STANDARD.encode(v.as_slice()))
            }
            Value::Uuid(Some(v)) => Self::Uuid(v.to_string()),
            Value::ChronoDateTimeUtc(Some(v)) => Self::DateTimeUtc(v.to_rfc3339()),
            Value::ChronoDateTimeWithTimeZone(Some(v)) => Self::DateTimeUtc(v.to_rfc3339()),
            Value::ChronoDateTime(Some(v)) => {
                Self::DateTimeNaive(v.format("%Y-%m-%dT%H:%M:%S%.f").to_string())
            }
            Value::ChronoDate(Some(v)) => Self::Date(v.format("%Y-%m-%d").to_string()),
            Value::ChronoTime(Some(v)) => Self::Time(v.format("%H:%M:%S%.f").to_string()),
            Value::Json(Some(v)) => Self::Json((**v).clone()),
            _ => Self::Null,
        }
    }

    /// 将 Java JDBC `ResultSet` 返回的 `TypedValue` 还原为 SeaORM `Value`。
    pub fn into_sea_value(self) -> Result<Value, String> {
        match self {
            Self::Null => Ok(Value::String(None)),
            Self::Bool(v) => Ok(Value::Bool(Some(v))),
            Self::I32(v) => Ok(Value::Int(Some(v))),
            Self::I64(v) => Ok(Value::BigInt(Some(v))),
            Self::U64(v) => Ok(Value::BigUnsigned(Some(v))),
            Self::F64(v) => Ok(Value::Double(Some(v))),
            Self::String(v) => Ok(Value::String(Some(v))),
            Self::Bytes(b64) => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| format!("invalid base64 bytes: {e}"))?;
                Ok(Value::Bytes(Some(bytes)))
            }
            Self::Uuid(s) => {
                let id = Uuid::parse_str(&s).map_err(|e| format!("invalid uuid `{s}`: {e}"))?;
                Ok(Value::Uuid(Some(id)))
            }
            Self::DateTimeUtc(s) => {
                let dt = chrono::DateTime::parse_from_rfc3339(&s)
                    .map_err(|e| format!("invalid rfc3339 datetime `{s}`: {e}"))?
                    .with_timezone(&chrono::Utc);
                Ok(Value::ChronoDateTimeUtc(Some(dt)))
            }
            Self::DateTimeNaive(s) => {
                let dt = chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M:%S%.f")
                    .or_else(|_| chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S%.f"))
                    .map_err(|e| format!("invalid naive datetime `{s}`: {e}"))?;
                Ok(Value::ChronoDateTime(Some(dt)))
            }
            Self::Date(s) => {
                let d = chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d")
                    .map_err(|e| format!("invalid date `{s}`: {e}"))?;
                Ok(Value::ChronoDate(Some(d)))
            }
            Self::Time(s) => {
                let t = chrono::NaiveTime::parse_from_str(&s, "%H:%M:%S%.f")
                    .map_err(|e| format!("invalid time `{s}`: {e}"))?;
                Ok(Value::ChronoTime(Some(t)))
            }
            Self::Json(v) => Ok(Value::Json(Some(Box::new(v)))),
        }
    }
}
