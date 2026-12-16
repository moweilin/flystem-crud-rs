#[cfg(feature = "audit")]
pub mod audit;
#[cfg(feature = "dict")]
pub mod dict;
#[cfg(feature = "menu")]
pub mod menu;
#[cfg(feature = "notice")]
pub mod notice;
#[cfg(feature = "setting")]
pub mod setting;

use thiserror::Error;

/// `flystem-system` 通用领域错误。
#[derive(Debug, Error)]
pub enum SystemError {
    #[error("无效请求: {0}")]
    BadRequest(String),
    #[error("记录不存在: {0}")]
    NotFound(String),
    #[error("数据冲突: {0}")]
    Conflict(String),
    #[error("加解密错误: {0}")]
    Crypto(String),
    #[error("数据库错误: {0}")]
    Db(#[from] sea_orm::DbErr),
}
