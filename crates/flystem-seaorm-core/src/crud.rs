//! 通用 SeaORM CRUD 工具：分页查询、软删除过滤与乐观锁版本校验。

use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, Select, sea_query::SimpleExpr,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 支持的 CRUD 细粒度操作枚举（默认开启全部 9 项，可在 `#[flystem_crud(ops(...), exclude_ops(...))]` 中精确配置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CrudOp {
    /// `GET /{domain}` 轻量分页
    List,
    /// `POST /{domain}/page` JsonQuery 条件分页
    Page,
    /// `POST /{domain}/count` JsonQuery 条件计数
    Count,
    /// `POST /{domain}/exists` JsonQuery 存在性判断
    Exists,
    /// `GET /{domain}/_meta` 单实体查询元信息
    Meta,
    /// `GET /{domain}/{id}` 按主键查询
    Get,
    /// `POST /{domain}` 新建
    Create,
    /// `PUT /{domain}/{id}` 更新
    Update,
    /// `DELETE /{domain}/{id}` 删除（含软删）
    Delete,
}

impl CrudOp {
    pub const ALL: &'static [Self] = &[
        Self::List,
        Self::Page,
        Self::Count,
        Self::Exists,
        Self::Meta,
        Self::Get,
        Self::Create,
        Self::Update,
        Self::Delete,
    ];
}

/// 代码生成分层枚举（默认开启全部 3 层）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CrudLayer {
    Repo,
    Service,
    Handler,
}

impl CrudLayer {
    pub const ALL: &'static [Self] = &[Self::Repo, Self::Service, Self::Handler];
}

/// 通用分页规格（1-based `page`，`page_size` 自动限幅到 `1..=200`）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PageSpec {
    pub page: u64,
    pub page_size: u64,
}

impl Default for PageSpec {
    fn default() -> Self {
        Self {
            page: 1,
            page_size: 20,
        }
    }
}

impl PageSpec {
    pub fn new(page: u64, page_size: u64) -> Self {
        Self { page, page_size }
    }

    pub fn normalized_page(self) -> u64 {
        self.page.max(1)
    }

    pub fn limit(self) -> u64 {
        self.page_size.clamp(1, 200)
    }
}

/// JSON:API 风格的关联实体摘要侧表字典：`Map<target_domain, Map<id, SummaryObject>>`。
pub type IncludedMap =
    std::collections::BTreeMap<String, std::collections::BTreeMap<String, serde_json::Value>>;

/// 通用分页查询结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PagedList<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub page: u64,
    pub page_size: u64,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub included: IncludedMap,
}

/// `POST .../list` 条件列表查询响应（携带可选关联摘要侧表 `included`，与 [`PagedList`] 风格一致）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ListResponse<T> {
    pub items: Vec<T>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub included: IncludedMap,
}

/// 对任意 SeaORM `Select<E>` 执行总数统计与分页拉取。
pub async fn paginate_select<E, C>(
    select: Select<E>,
    db: &C,
    spec: PageSpec,
) -> Result<PagedList<E::Model>, DbErr>
where
    E: EntityTrait,
    E::Model: Send + Sync,
    C: ConnectionTrait,
{
    let page = spec.normalized_page();
    let page_size = spec.limit();
    let paginator = select.paginate(db, page_size);
    let total = paginator.num_items().await?;
    let items = paginator.fetch_page(page - 1).await?;
    Ok(PagedList {
        items,
        total,
        page,
        page_size,
        included: IncludedMap::new(),
    })
}

/// 框架无关的通用 CRUD 业务错误，供 `service` 层在 Axum 与 FFI 等多目标间复用。
#[derive(Debug, Error)]
pub enum CrudError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Unauthorized(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("数据库错误: {0}")]
    Db(#[from] DbErr),
    #[error("{0}")]
    Internal(String),
}

impl CrudError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::Conflict(msg.into())
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::Unauthorized(msg.into())
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::Forbidden(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    /// 跨语言统一错误码，供 FFI JSON 信封返回。
    pub fn code(&self) -> &'static str {
        match self {
            Self::BadRequest(_) => "BAD_REQUEST",
            Self::NotFound(_) => "NOT_FOUND",
            Self::Conflict(_) => "CONFLICT",
            Self::Unauthorized(_) => "UNAUTHORIZED",
            Self::Forbidden(_) => "FORBIDDEN",
            Self::Db(_) => "DB_ERROR",
            Self::Internal(_) => "INTERNAL",
        }
    }
}

impl From<OptimisticLockError> for CrudError {
    fn from(err: OptimisticLockError) -> Self {
        Self::Conflict(err.to_string())
    }
}

/// 乐观锁冲突错误。
#[derive(Debug, Error)]
#[error("数据已被其他请求修改（期望版本 {expected}，实际版本 {actual}），请刷新后重试")]
pub struct OptimisticLockError {
    pub expected: i32,
    pub actual: i32,
}

/// 校验客户端提交的乐观锁版本与库内版本是否一致。
pub fn check_version(expected: i32, actual: i32) -> Result<(), OptimisticLockError> {
    if expected != actual {
        return Err(OptimisticLockError { expected, actual });
    }
    Ok(())
}

/// 计算下一个乐观锁版本号（饱和递增，避免溢出）。
pub fn next_version(current: i32) -> i32 {
    current.saturating_add(1)
}

/// 软删除未删过滤条件（约定 `deleted_at = 0` 表示未删除）。
pub fn not_deleted<Col: ColumnTrait>(col: Col) -> SimpleExpr {
    col.eq(0_i64)
}
