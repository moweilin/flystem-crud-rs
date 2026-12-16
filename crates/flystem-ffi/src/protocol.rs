//! FFI JSON 协议与 SeaORM `Value` ↔ JSON 双向类型化编解码。

use std::collections::BTreeMap;

use base64::Engine as _;
use flystem_seaorm_core::crud::CrudError;
use sea_orm::Value;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 统一 FFI CRUD 调用请求信封。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FfiRequest {
    /// 实体模块名（与生成的 `pub mod <entity>` 一致）
    pub entity: String,
    /// 操作名：`list` | `get` | `create` | `update` | `delete`
    pub action: String,
    /// 可选操作人 UUID（用于审计字段 `created_by` / `updated_by`）
    #[serde(default)]
    pub actor_id: Option<Uuid>,
    /// 操作参数载荷（JSON 对象）
    #[serde(default)]
    pub payload: serde_json::Value,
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
