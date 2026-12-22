//! 跨语言统一 `JsonQuery` 过滤树、排序、分页与 `QueryMeta` 引擎。
//!
//! 线协议与 `flystem-spring-crud`（`json-query.md`）保持完全一致：
//! - `filter`：`{ "and": [...] }` / `{ "or": [...] }` / `{ "not": {...} }` / `{ "field", "op", "args" }`
//! - `sort`：`[{ "field": "createdAt", "dir": "desc" }]`
//! - `page`：`{ "currentPage": 1, "pageSize": 20 }`（同时兼容 `page` / `page_size`）
//! - 操作符白名单按字段类型族校验，故意不暴露原始 `like`（使用 `contains` / `starts_with` / `ends_with`）
//! - 租户字段禁止出现在 `filter` / `sort` 中，违规统一返回 `CrudError::BadRequest`

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, EntityTrait, Order,
    PaginatorTrait, QueryFilter, QueryOrder, Select, Value,
    sea_query::{Alias, Expr, ExprTrait, Query as SeaQuery, SimpleExpr},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::crud::{CrudError, IncludedMap, PageSpec, PagedList, paginate_select};

fn default_current_page() -> u64 {
    1
}

fn default_page_size() -> u64 {
    20
}

fn default_sort_dir() -> String {
    "asc".to_string()
}

/// 分页参数（Rust 侧统一 `snake_case`：`page` / `page_size`，同时兼容反序列化 `currentPage` / `pageSize`）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct QueryPage {
    #[serde(
        rename = "page",
        alias = "current_page",
        alias = "currentPage",
        default = "default_current_page"
    )]
    pub current_page: u64,
    #[serde(
        rename = "page_size",
        alias = "pageSize",
        default = "default_page_size"
    )]
    pub page_size: u64,
}

impl Default for QueryPage {
    fn default() -> Self {
        Self {
            current_page: default_current_page(),
            page_size: default_page_size(),
        }
    }
}

impl From<QueryPage> for PageSpec {
    fn from(p: QueryPage) -> Self {
        PageSpec::new(p.current_page, p.page_size)
    }
}

/// 供 `COUNT` / `EXISTS` 使用的查询条件（`filter` + `sort`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema),
    schema(example = json!({}))
)]
pub struct JsonQuery {
    #[serde(default)]
    pub filter: Option<FilterNode>,
    #[serde(default)]
    pub sort: Vec<SortSpec>,
}

/// 供 `PAGE` / `LIST` 使用的分页查询条件（`filter` + `sort` + `page` + 可选 `include` 关联摘要）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema),
    schema(example = json!({ "page": { "page": 1, "page_size": 20 } }))
)]
pub struct PageJsonQuery {
    #[serde(default)]
    pub filter: Option<FilterNode>,
    #[serde(default)]
    pub sort: Vec<SortSpec>,
    #[serde(default)]
    pub page: Option<QueryPage>,
    /// 可选：按需批量携带的直接或间接关联路径（如 `["category", "category.kind"]`），结果以 JSON:API 侧表 `included` 返回
    #[serde(default)]
    pub include: Vec<String>,
}

impl PageJsonQuery {
    pub fn as_json_query(&self) -> JsonQuery {
        JsonQuery {
            filter: self.filter.clone(),
            sort: self.sort.clone(),
        }
    }

    pub fn page_spec(&self) -> PageSpec {
        self.page.unwrap_or_default().into()
    }
}

/// 过滤树节点：每个 JSON 对象严格对应 `and` / `or` / `not` / 叶子 之一。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(untagged, deny_unknown_fields)]
pub enum FilterNode {
    And {
        #[cfg_attr(feature = "openapi", schema(no_recursion))]
        and: Vec<FilterNode>,
    },
    Or {
        #[cfg_attr(feature = "openapi", schema(no_recursion))]
        or: Vec<FilterNode>,
    },
    Not {
        #[cfg_attr(feature = "openapi", schema(no_recursion))]
        not: Box<FilterNode>,
    },
    Leaf {
        field: String,
        op: QueryOp,
        #[serde(default)]
        args: Vec<serde_json::Value>,
    },
}

impl FilterNode {
    pub fn and(nodes: impl IntoIterator<Item = FilterNode>) -> Self {
        Self::And {
            and: nodes.into_iter().collect(),
        }
    }

    pub fn or(nodes: impl IntoIterator<Item = FilterNode>) -> Self {
        Self::Or {
            or: nodes.into_iter().collect(),
        }
    }

    pub fn not(node: FilterNode) -> Self {
        Self::Not {
            not: Box::new(node),
        }
    }

    pub fn leaf(field: impl Into<String>, op: QueryOp, args: Vec<serde_json::Value>) -> Self {
        Self::Leaf {
            field: field.into(),
            op,
            args,
        }
    }
}

/// 支持的过滤操作符（与 `json-query.md` 线名 100% 一致，故意不提供原始 `like`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum QueryOp {
    IsNull,
    IsNotNull,
    Eq,
    Ne,
    In,
    NotIn,
    Gt,
    Gte,
    Lt,
    Lte,
    Between,
    Contains,
    StartsWith,
    EndsWith,
}

/// 排序方向枚举（用于 OpenAPI Schema 约束为 `asc` / `desc` 两项）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "lowercase")]
pub enum SortDir {
    #[default]
    Asc,
    Desc,
}

/// 排序项。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SortSpec {
    pub field: String,
    #[serde(default = "default_sort_dir")]
    #[cfg_attr(feature = "openapi", schema(inline, value_type = SortDir, default = "asc"))]
    pub dir: String,
}

/// 字段类型枚举：同时用于 `QueryMeta` 序列化、推导允许的 `QueryOp` 白名单及 JSON 参数校验。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Bool,
    String,
    Int,
    Float,
    Uuid,
    DateTimeUtc,
    DateTimeNaive,
    Date,
    Time,
    Other,
}

/// 当前编译期配置的用户 ID 对应的 [`FieldKind`]（随 `user-id-*` feature 自动切换）。
#[cfg(feature = "user-id-i64")]
pub const USER_ID_FIELD_KIND: FieldKind = FieldKind::Int;
#[cfg(feature = "user-id-string")]
pub const USER_ID_FIELD_KIND: FieldKind = FieldKind::String;
#[cfg(not(any(feature = "user-id-i64", feature = "user-id-string")))]
pub const USER_ID_FIELD_KIND: FieldKind = FieldKind::Uuid;

/// 当前编译期配置的租户 ID 对应的 [`FieldKind`]（随 `tenant-id-*` feature 自动切换）。
#[cfg(feature = "tenant-id-i64")]
pub const TENANT_ID_FIELD_KIND: FieldKind = FieldKind::Int;
#[cfg(feature = "tenant-id-string")]
pub const TENANT_ID_FIELD_KIND: FieldKind = FieldKind::String;
#[cfg(not(any(feature = "tenant-id-i64", feature = "tenant-id-string")))]
pub const TENANT_ID_FIELD_KIND: FieldKind = FieldKind::Uuid;

impl FieldKind {
    /// 按 `json-query.md` 规则返回该类型族允许的操作符白名单。
    pub fn allowed_ops(self) -> &'static [QueryOp] {
        use QueryOp::*;
        match self {
            Self::Bool => &[IsNull, IsNotNull, Eq, Ne],
            Self::String => &[
                IsNull, IsNotNull, Eq, Ne, In, NotIn, Contains, StartsWith, EndsWith,
            ],
            Self::Int
            | Self::Float
            | Self::DateTimeUtc
            | Self::DateTimeNaive
            | Self::Date
            | Self::Time => &[IsNull, IsNotNull, Eq, Ne, In, NotIn, Gt, Gte, Lt, Lte, Between],
            Self::Uuid | Self::Other => &[IsNull, IsNotNull, Eq, Ne, In, NotIn],
        }
    }

    pub fn supports(self, op: QueryOp) -> bool {
        self.allowed_ops().contains(&op)
    }
}

/// `GET .../_meta` 返回的单字段元信息（统一 `snake_case`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct QueryFieldMeta {
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: FieldKind,
    pub column: String,
    #[serde(skip)]
    #[cfg_attr(feature = "openapi", schema(ignore))]
    pub tenant_field: bool,
    pub operators: Vec<QueryOp>,
}

/// 实体关系类型（供 `QueryMeta.relations` 与递归 `EXISTS` 关联引擎使用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    BelongsTo,
    HasOne,
    HasMany,
}

/// `QueryMeta.relations` 中的单条关系描述符（供前端条件构建器沿全局 `/api/_meta` 自动展开多跳关联字段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct QueryRelationMeta {
    pub name: String,
    pub kind: RelationKind,
    pub target_domain: String,
    pub from_column: String,
    pub to_column: String,
}

/// 静态字段描述符（供运行时多跳关系 `EXISTS` 子查询校验字段类型与租户隔离）。
#[derive(Debug, Clone, Copy)]
pub struct DynamicFieldDef {
    pub name: &'static str,
    pub kind: FieldKind,
    pub tenant_field: bool,
}

/// 静态 1 跳关系边（通过 `target_fn` 指向目标实体的 [`EntityQueryDescriptor`]，天然支持跨 crate 任意多跳递归）。
#[derive(Debug, Clone, Copy)]
pub struct RelationEdge {
    pub name: &'static str,
    pub kind: RelationKind,
    pub from_column: &'static str,
    pub to_column: &'static str,
    pub target_fn: fn() -> &'static EntityQueryDescriptor,
}

/// 轻量级实体摘要（仅主键与可选显示名，由窄列投影查询直接构造）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EntitySummary {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// 从 SeaORM 原始 [`sea_orm::QueryResult`] 按 [`FieldKind`] 安全解码单列为 JSON 值
/// （避免 SQLite `Uuid` BLOB 经 `into_json()` 序列化为字节数组）。
pub fn read_query_result_json(
    row: &sea_orm::QueryResult,
    col: &str,
    kind: FieldKind,
) -> Option<serde_json::Value> {
    match kind {
        FieldKind::Uuid => row
            .try_get::<Option<uuid::Uuid>>("", col)
            .ok()
            .flatten()
            .map(|u| serde_json::Value::String(u.to_string())),
        FieldKind::String => row
            .try_get::<Option<String>>("", col)
            .ok()
            .flatten()
            .map(serde_json::Value::String),
        FieldKind::Bool => row
            .try_get::<Option<bool>>("", col)
            .ok()
            .flatten()
            .map(serde_json::Value::Bool),
        FieldKind::Int => row
            .try_get::<Option<i64>>("", col)
            .ok()
            .flatten()
            .map(|n| serde_json::Value::Number(n.into())),
        FieldKind::Float => row
            .try_get::<Option<f64>>("", col)
            .ok()
            .flatten()
            .and_then(serde_json::Number::from_f64)
            .map(serde_json::Value::Number),
        FieldKind::DateTimeUtc => row
            .try_get::<Option<chrono::DateTime<chrono::Utc>>>("", col)
            .ok()
            .flatten()
            .map(|d| serde_json::Value::String(d.to_rfc3339())),
        FieldKind::DateTimeNaive => row
            .try_get::<Option<chrono::NaiveDateTime>>("", col)
            .ok()
            .flatten()
            .map(|d| serde_json::Value::String(d.to_string())),
        FieldKind::Date => row
            .try_get::<Option<chrono::NaiveDate>>("", col)
            .ok()
            .flatten()
            .map(|d| serde_json::Value::String(d.to_string())),
        FieldKind::Time => row
            .try_get::<Option<chrono::NaiveTime>>("", col)
            .ok()
            .flatten()
            .map(|t| serde_json::Value::String(t.to_string())),
        FieldKind::Other => row
            .try_get::<Option<serde_json::Value>>("", col)
            .ok()
            .flatten()
            .or_else(|| {
                row.try_get::<Option<String>>("", col)
                    .ok()
                    .flatten()
                    .map(serde_json::Value::String)
            }),
    }
}

/// 从 [`sea_orm::QueryResult`] 按主键 [`FieldKind`] 安全解码主键字符串。
pub fn read_query_result_pk(
    row: &sea_orm::QueryResult,
    col: &str,
    kind: FieldKind,
) -> Option<String> {
    match read_query_result_json(row, col, kind)? {
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Number(n) => Some(n.to_string()),
        other => Some(other.to_string()),
    }
}

/// 编译期零开销 `DisplayName` 探测包装器（autoref specialization）：
/// 仅当实体显式实现 [`crate::DisplayName`] 时返回 `Some(model.display_name())`，未实现时严格返回 `None`（不猜测任何字段名）。
///
/// 调用方式：
/// ```ignore
/// use flystem_seaorm_core::query::{DisplayNameProbe, TryDisplayName as _, TryDisplayNameFallback as _};
/// let name = (&DisplayNameProbe(&model)).try_display_name();
/// ```
pub struct DisplayNameProbe<'a, T>(pub &'a T);

pub trait TryDisplayName {
    fn try_display_name(&self) -> Option<&str>;
}

impl<T: crate::DisplayName> TryDisplayName for DisplayNameProbe<'_, T> {
    fn try_display_name(&self) -> Option<&str> {
        Some(self.0.display_name())
    }
}

pub trait TryDisplayNameFallback {
    fn try_display_name(&self) -> Option<&str>;
}

impl<T> TryDisplayNameFallback for &DisplayNameProbe<'_, T> {
    fn try_display_name(&self) -> Option<&str> {
        None
    }
}

/// 批量加载关联实体摘要的异步函数指针（每跳 1 条 `WHERE <match_col> IN (...)` SQL，杜绝 N+1）。
pub type SummaryLoaderFn = for<'a> fn(
    &'a DatabaseConnection,
    &'a str,
    &'a [serde_json::Value],
    &'a [&'static str],
) -> Pin<
    Box<dyn Future<Output = Result<Vec<(String, serde_json::Value)>, CrudError>> + Send + 'a>,
>;

/// 实体运行时查询图描述符（包含本表名、是否软删、可查询字段、1 跳关系边与批量摘要加载器）。
#[derive(Debug, Clone, Copy)]
pub struct EntityQueryDescriptor {
    pub domain: &'static str,
    pub table_name: &'static str,
    pub has_soft_delete: bool,
    pub fields: &'static [DynamicFieldDef],
    pub relations: &'static [RelationEdge],
    pub load_summaries_fn: Option<SummaryLoaderFn>,
}

/// 默认多跳关联最大深度保护（防恶意超深嵌套 DoS）。
pub const MAX_RELATION_DEPTH: usize = 8;

/// `GET .../_meta` 或聚合 `GET /api/_meta` 返回的实体查询元信息（统一 `snake_case`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct QueryMeta {
    pub domain: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    pub fields: Vec<QueryFieldMeta>,
    pub relations: Vec<QueryRelationMeta>,
}

impl QueryMeta {
    /// 按调用者是否为管理员（`admin`）裁剪字段元信息：非管理员隐藏所有 `tenant_field` 字段。
    pub fn for_role(mut self, is_admin: bool) -> Self {
        if !is_admin {
            self.fields.retain(|f| !f.tenant_field);
        }
        self
    }
}

/// 字段解析结果：将逻辑字段名绑定到 SeaORM 列、类型族与租户标记。
#[derive(Debug, Clone, Copy)]
pub struct QueryFieldBinding<C: ColumnTrait> {
    pub column: C,
    pub kind: FieldKind,
    pub tenant_field: bool,
}

/// 单个可查询字段的编译期描述符（统一 `snake_case`，直接绑定 SeaORM `Column` 与 `FieldKind`）。
#[derive(Debug, Clone, Copy)]
pub struct QueryFieldDef<C: ColumnTrait> {
    pub name: &'static str,
    pub column: C,
    pub kind: FieldKind,
    pub tenant_field: bool,
}

impl<C: ColumnTrait> QueryFieldDef<C> {
    pub const fn new(name: &'static str, column: C, kind: FieldKind) -> Self {
        Self {
            name,
            column,
            kind,
            tenant_field: false,
        }
    }

    pub const fn tenant(mut self) -> Self {
        self.tenant_field = true;
        self
    }

    pub fn matches_name(self, input: &str) -> bool {
        input == self.name
    }

    pub const fn to_binding(self) -> QueryFieldBinding<C> {
        QueryFieldBinding {
            column: self.column,
            kind: self.kind,
            tenant_field: self.tenant_field,
        }
    }

    pub fn to_meta(self) -> QueryFieldMeta {
        QueryFieldMeta {
            name: self.name.to_string(),
            field_type: self.kind,
            column: self.name.to_string(),
            tenant_field: self.tenant_field,
            operators: self.kind.allowed_ops().to_vec(),
        }
    }

    pub fn eq(self, v: impl Into<serde_json::Value>) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::Eq, vec![v.into()])
    }

    pub fn ne(self, v: impl Into<serde_json::Value>) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::Ne, vec![v.into()])
    }

    pub fn gt(self, v: impl Into<serde_json::Value>) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::Gt, vec![v.into()])
    }

    pub fn gte(self, v: impl Into<serde_json::Value>) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::Gte, vec![v.into()])
    }

    pub fn lt(self, v: impl Into<serde_json::Value>) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::Lt, vec![v.into()])
    }

    pub fn lte(self, v: impl Into<serde_json::Value>) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::Lte, vec![v.into()])
    }

    pub fn between(
        self,
        from: impl Into<serde_json::Value>,
        to: impl Into<serde_json::Value>,
    ) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::Between, vec![from.into(), to.into()])
    }

    pub fn is_in<V: Into<serde_json::Value>>(self, vals: impl IntoIterator<Item = V>) -> FilterNode {
        FilterNode::leaf(
            self.name,
            QueryOp::In,
            vals.into_iter().map(Into::into).collect(),
        )
    }

    pub fn not_in<V: Into<serde_json::Value>>(
        self,
        vals: impl IntoIterator<Item = V>,
    ) -> FilterNode {
        FilterNode::leaf(
            self.name,
            QueryOp::NotIn,
            vals.into_iter().map(Into::into).collect(),
        )
    }

    pub fn contains(self, s: impl Into<String>) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::Contains, vec![serde_json::Value::String(s.into())])
    }

    pub fn starts_with(self, s: impl Into<String>) -> FilterNode {
        FilterNode::leaf(
            self.name,
            QueryOp::StartsWith,
            vec![serde_json::Value::String(s.into())],
        )
    }

    pub fn ends_with(self, s: impl Into<String>) -> FilterNode {
        FilterNode::leaf(
            self.name,
            QueryOp::EndsWith,
            vec![serde_json::Value::String(s.into())],
        )
    }

    pub fn is_null(self) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::IsNull, Vec::new())
    }

    pub fn is_not_null(self) -> FilterNode {
        FilterNode::leaf(self.name, QueryOp::IsNotNull, Vec::new())
    }

    pub fn asc(self) -> SortSpec {
        SortSpec {
            field: self.name.to_string(),
            dir: "asc".to_string(),
        }
    }

    pub fn desc(self) -> SortSpec {
        SortSpec {
            field: self.name.to_string(),
            dir: "desc".to_string(),
        }
    }
}

/// 从 `QueryField::ALL` 切片中按名称（camelCase 或 snake_case）解析字段绑定。
pub fn resolve_from_slice<C: ColumnTrait>(
    fields: &[QueryFieldDef<C>],
    name: &str,
) -> Option<QueryFieldBinding<C>> {
    fields
        .iter()
        .copied()
        .find(|f| f.matches_name(name))
        .map(QueryFieldDef::to_binding)
}

/// 由代码生成器为每个实体实现的字段白名单解析器。
pub trait QueryFieldResolver<C: ColumnTrait> {
    fn resolve_field(name: &str) -> Option<QueryFieldBinding<C>>;

    /// 可选：返回当前实体的静态查询图描述符（用于解析多跳关联点分路径如 `category.kind.name`）。
    fn entity_descriptor() -> Option<&'static EntityQueryDescriptor> {
        None
    }
}

/// 将 `FilterNode` 校验并编译为 SeaORM `Condition`。
pub fn build_condition<C, R>(node: &FilterNode) -> Result<Condition, CrudError>
where
    C: ColumnTrait,
    R: QueryFieldResolver<C>,
{
    match node {
        FilterNode::And { and } => {
            if and.is_empty() {
                return Err(CrudError::bad_request("filter.and 至少需要一个子节点"));
            }
            let mut cond = Condition::all();
            for child in and {
                cond = cond.add(build_condition::<C, R>(child)?);
            }
            Ok(cond)
        }
        FilterNode::Or { or } => {
            if or.is_empty() {
                return Err(CrudError::bad_request("filter.or 至少需要一个子节点"));
            }
            let mut cond = Condition::any();
            for child in or {
                cond = cond.add(build_condition::<C, R>(child)?);
            }
            Ok(cond)
        }
        FilterNode::Not { not } => Ok(build_condition::<C, R>(not)?.not()),
        FilterNode::Leaf { field, op, args } => {
            let expr = build_leaf_expr::<C, R>(field, *op, args)?;
            Ok(Condition::all().add(expr))
        }
    }
}

fn build_leaf_expr<C, R>(
    field: &str,
    op: QueryOp,
    args: &[serde_json::Value],
) -> Result<SimpleExpr, CrudError>
where
    C: ColumnTrait,
    R: QueryFieldResolver<C>,
{
    if field.contains('.') {
        let Some(root_desc) = R::entity_descriptor() else {
            return Err(CrudError::bad_request(format!(
                "当前实体尚未配置关联下钻路径 `{field}`"
            )));
        };
        return build_relation_path_expr(root_desc, field, op, args);
    }
    let binding = R::resolve_field(field)
        .ok_or_else(|| CrudError::bad_request(format!("不允许查询未知字段 `{field}`")))?;
    if binding.tenant_field {
        return Err(CrudError::bad_request(format!(
            "租户字段 `{field}` 禁止出现在 filter 中"
        )));
    }
    if !binding.kind.supports(op) {
        return Err(CrudError::bad_request(format!(
            "字段 `{field}` 不支持操作符 `{op:?}`"
        )));
    }

    let col = binding.column;
    match op {
        QueryOp::IsNull => {
            if !args.is_empty() {
                return Err(CrudError::bad_request("is_null 不接受参数"));
            }
            Ok(col.is_null())
        }
        QueryOp::IsNotNull => {
            if !args.is_empty() {
                return Err(CrudError::bad_request("is_not_null 不接受参数"));
            }
            Ok(col.is_not_null())
        }
        QueryOp::Eq => Ok(col.eq(parse_single_value(field, binding.kind, args)?)),
        QueryOp::Ne => Ok(col.ne(parse_single_value(field, binding.kind, args)?)),
        QueryOp::Gt => Ok(col.gt(parse_single_value(field, binding.kind, args)?)),
        QueryOp::Gte => Ok(col.gte(parse_single_value(field, binding.kind, args)?)),
        QueryOp::Lt => Ok(col.lt(parse_single_value(field, binding.kind, args)?)),
        QueryOp::Lte => Ok(col.lte(parse_single_value(field, binding.kind, args)?)),
        QueryOp::Between => {
            if args.len() != 2 {
                return Err(CrudError::bad_request(format!(
                    "字段 `{field}` 的 between 需要 2 个参数"
                )));
            }
            let from = parse_json_arg(field, binding.kind, &args[0])?;
            let to = parse_json_arg(field, binding.kind, &args[1])?;
            Ok(col.between(from, to))
        }
        QueryOp::In => {
            let vals = parse_list_values(field, binding.kind, args)?;
            Ok(col.is_in(vals))
        }
        QueryOp::NotIn => {
            let vals = parse_list_values(field, binding.kind, args)?;
            Ok(col.is_not_in(vals))
        }
        QueryOp::Contains => Ok(col.contains(parse_single_string(field, args)?)),
        QueryOp::StartsWith => Ok(col.starts_with(parse_single_string(field, args)?)),
        QueryOp::EndsWith => Ok(col.ends_with(parse_single_string(field, args)?)),
    }
}

fn build_relation_path_expr(
    root_desc: &'static EntityQueryDescriptor,
    full_path: &str,
    op: QueryOp,
    args: &[serde_json::Value],
) -> Result<SimpleExpr, CrudError> {
    let segments: Vec<&str> = full_path.split('.').collect();
    if segments.len() < 2 || segments.iter().any(|s| s.trim().is_empty()) {
        return Err(CrudError::bad_request(format!(
            "非法的关联字段路径 `{full_path}`"
        )));
    }
    let hops = &segments[..segments.len() - 1];
    let leaf_field = segments[segments.len() - 1];
    if hops.len() > MAX_RELATION_DEPTH {
        return Err(CrudError::bad_request(format!(
            "关联路径 `{full_path}` 超过最大允许深度（最多 {MAX_RELATION_DEPTH} 跳）"
        )));
    }
    build_relation_exists_expr(
        root_desc,
        root_desc.table_name,
        hops,
        leaf_field,
        full_path,
        op,
        args,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_relation_exists_expr(
    parent_desc: &'static EntityQueryDescriptor,
    parent_ref: &str,
    hops: &[&str],
    leaf_field: &str,
    full_path: &str,
    op: QueryOp,
    args: &[serde_json::Value],
    depth: usize,
) -> Result<SimpleExpr, CrudError> {
    let rel_name = hops[0];
    let edge = parent_desc
        .relations
        .iter()
        .find(|r| r.name == rel_name)
        .ok_or_else(|| {
            CrudError::bad_request(format!(
                "实体 `{}` 不存在关联关系 `{rel_name}`（路径 `{full_path}`）",
                parent_desc.domain
            ))
        })?;
    let target_desc = (edge.target_fn)();
    let alias_name = format!("_r{depth}");
    let alias = Alias::new(&alias_name);

    let mut sub = SeaQuery::select();
    sub.expr(Expr::val(1_i32))
        .from_as(Alias::new(target_desc.table_name), alias.clone())
        .and_where(
            Expr::col((alias.clone(), Alias::new(edge.to_column)))
                .equals((Alias::new(parent_ref), Alias::new(edge.from_column))),
        );

    if target_desc.has_soft_delete {
        sub.and_where(Expr::col((alias.clone(), Alias::new("deleted_at"))).eq(0_i64));
    }

    let inner_expr = if hops.len() > 1 {
        build_relation_exists_expr(
            target_desc,
            &alias_name,
            &hops[1..],
            leaf_field,
            full_path,
            op,
            args,
            depth + 1,
        )?
    } else {
        let leaf_def = target_desc
            .fields
            .iter()
            .find(|f| f.name == leaf_field)
            .ok_or_else(|| {
                CrudError::bad_request(format!(
                    "关联实体 `{}` 不存在可查询字段 `{leaf_field}`（路径 `{full_path}`）",
                    target_desc.domain
                ))
            })?;
        if leaf_def.tenant_field {
            return Err(CrudError::bad_request(format!(
                "租户字段 `{full_path}` 禁止出现在 filter 中"
            )));
        }
        if !leaf_def.kind.supports(op) {
            return Err(CrudError::bad_request(format!(
                "字段 `{full_path}` 不支持操作符 `{op:?}`"
            )));
        }
        build_dynamic_column_expr(
            Expr::col((alias, Alias::new(leaf_def.name))),
            full_path,
            leaf_def.kind,
            op,
            args,
        )?
    };

    sub.and_where(inner_expr);
    Ok(Expr::exists(sub))
}

fn build_dynamic_column_expr(
    col_expr: SimpleExpr,
    field: &str,
    kind: FieldKind,
    op: QueryOp,
    args: &[serde_json::Value],
) -> Result<SimpleExpr, CrudError> {
    match op {
        QueryOp::IsNull => {
            if !args.is_empty() {
                return Err(CrudError::bad_request("is_null 不接受参数"));
            }
            Ok(col_expr.is_null())
        }
        QueryOp::IsNotNull => {
            if !args.is_empty() {
                return Err(CrudError::bad_request("is_not_null 不接受参数"));
            }
            Ok(col_expr.is_not_null())
        }
        QueryOp::Eq => Ok(col_expr.eq(parse_single_value(field, kind, args)?)),
        QueryOp::Ne => Ok(col_expr.ne(parse_single_value(field, kind, args)?)),
        QueryOp::Gt => Ok(col_expr.gt(parse_single_value(field, kind, args)?)),
        QueryOp::Gte => Ok(col_expr.gte(parse_single_value(field, kind, args)?)),
        QueryOp::Lt => Ok(col_expr.lt(parse_single_value(field, kind, args)?)),
        QueryOp::Lte => Ok(col_expr.lte(parse_single_value(field, kind, args)?)),
        QueryOp::Between => {
            if args.len() != 2 {
                return Err(CrudError::bad_request(format!(
                    "字段 `{field}` 的 between 需要 2 个参数"
                )));
            }
            let from = parse_json_arg(field, kind, &args[0])?;
            let to = parse_json_arg(field, kind, &args[1])?;
            Ok(col_expr.between(from, to))
        }
        QueryOp::In => {
            let vals = parse_list_values(field, kind, args)?;
            Ok(col_expr.is_in(vals))
        }
        QueryOp::NotIn => {
            let vals = parse_list_values(field, kind, args)?;
            Ok(col_expr.is_not_in(vals))
        }
        QueryOp::Contains => Ok(col_expr.like(format!("%{}%", parse_single_string(field, args)?))),
        QueryOp::StartsWith => Ok(col_expr.like(format!("{}%", parse_single_string(field, args)?))),
        QueryOp::EndsWith => Ok(col_expr.like(format!("%{}", parse_single_string(field, args)?))),
    }
}

fn parse_single_value(
    field: &str,
    kind: FieldKind,
    args: &[serde_json::Value],
) -> Result<Value, CrudError> {
    if args.len() != 1 {
        return Err(CrudError::bad_request(format!(
            "字段 `{field}` 该操作符需要恰好 1 个参数"
        )));
    }
    parse_json_arg(field, kind, &args[0])
}

fn parse_single_string(field: &str, args: &[serde_json::Value]) -> Result<String, CrudError> {
    if args.len() != 1 {
        return Err(CrudError::bad_request(format!(
            "字段 `{field}` 文本匹配操作符需要恰好 1 个字符串参数"
        )));
    }
    args[0]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| CrudError::bad_request(format!("字段 `{field}` 需要字符串参数")))
}

fn parse_list_values(
    field: &str,
    kind: FieldKind,
    args: &[serde_json::Value],
) -> Result<Vec<Value>, CrudError> {
    // 兼容 [v1, v2, ...] 与单层嵌套 [[v1, v2, ...]]（json-query.md §5）
    let slice: &[serde_json::Value] = if args.len() == 1 {
        if let Some(arr) = args[0].as_array() {
            arr.as_slice()
        } else {
            args
        }
    } else {
        args
    };
    if slice.is_empty() {
        return Err(CrudError::bad_request(format!(
            "字段 `{field}` 的 in/not_in 参数列表不能为空"
        )));
    }
    slice
        .iter()
        .map(|v| parse_json_arg(field, kind, v))
        .collect()
}

fn parse_json_arg(
    field: &str,
    kind: FieldKind,
    val: &serde_json::Value,
) -> Result<Value, CrudError> {
    if val.is_null() {
        return Err(CrudError::bad_request(format!(
            "字段 `{field}` 参数不能为 null（空值判断请使用 is_null / is_not_null）"
        )));
    }
    match kind {
        FieldKind::Bool => val
            .as_bool()
            .map(Value::from)
            .ok_or_else(|| CrudError::bad_request(format!("字段 `{field}` 需要布尔值"))),
        FieldKind::String | FieldKind::Other => match val {
            serde_json::Value::String(s) => Ok(Value::from(s.clone())),
            serde_json::Value::Number(n) => Ok(Value::from(n.to_string())),
            serde_json::Value::Bool(b) => Ok(Value::from(b.to_string())),
            _ => Err(CrudError::bad_request(format!("字段 `{field}` 需要标量值"))),
        },
        FieldKind::Int => val
            .as_i64()
            .or_else(|| val.as_str().and_then(|s| s.parse::<i64>().ok()))
            .map(Value::from)
            .ok_or_else(|| CrudError::bad_request(format!("字段 `{field}` 需要整数值"))),
        FieldKind::Float => val
            .as_f64()
            .or_else(|| val.as_str().and_then(|s| s.parse::<f64>().ok()))
            .map(Value::from)
            .ok_or_else(|| CrudError::bad_request(format!("字段 `{field}` 需要浮点数值"))),
        FieldKind::Uuid => {
            let s = val
                .as_str()
                .ok_or_else(|| CrudError::bad_request(format!("字段 `{field}` 需要 UUID 字符串")))?;
            let id = Uuid::parse_str(s)
                .map_err(|e| CrudError::bad_request(format!("字段 `{field}` UUID 格式非法: {e}")))?;
            Ok(Value::from(id))
        }
        FieldKind::DateTimeUtc => {
            let s = val.as_str().ok_or_else(|| {
                CrudError::bad_request(format!("字段 `{field}` 需要 RFC3339 时间字符串"))
            })?;
            let dt = DateTime::parse_from_rfc3339(s)
                .map_err(|e| {
                    CrudError::bad_request(format!("字段 `{field}` 时间格式非法（需 RFC3339）: {e}"))
                })?
                .with_timezone(&Utc);
            Ok(Value::from(dt))
        }
        FieldKind::DateTimeNaive => {
            let s = val.as_str().ok_or_else(|| {
                CrudError::bad_request(format!("字段 `{field}` 需要日期时间字符串"))
            })?;
            let dt = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f")
                .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f"))
                .map_err(|e| {
                    CrudError::bad_request(format!("字段 `{field}` 日期时间格式非法: {e}"))
                })?;
            Ok(Value::from(dt))
        }
        FieldKind::Date => {
            let s = val
                .as_str()
                .ok_or_else(|| CrudError::bad_request(format!("字段 `{field}` 需要日期字符串")))?;
            let d = NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .map_err(|e| CrudError::bad_request(format!("字段 `{field}` 日期格式非法: {e}")))?;
            Ok(Value::from(d))
        }
        FieldKind::Time => {
            let s = val
                .as_str()
                .ok_or_else(|| CrudError::bad_request(format!("字段 `{field}` 需要时间字符串")))?;
            let t = NaiveTime::parse_from_str(s, "%H:%M:%S%.f")
                .map_err(|e| CrudError::bad_request(format!("字段 `{field}` 时间格式非法: {e}")))?;
            Ok(Value::from(t))
        }
    }
}

/// 将 `JsonQuery`（`filter` + `sort`）应用到 `Select<E>`。
pub fn apply_json_query<E, R>(
    mut select: Select<E>,
    query: &JsonQuery,
) -> Result<Select<E>, CrudError>
where
    E: EntityTrait,
    R: QueryFieldResolver<E::Column>,
{
    if let Some(ref filter) = query.filter {
        let cond = build_condition::<E::Column, R>(filter)?;
        select = select.filter(cond);
    }

    for spec in &query.sort {
        if spec.field.contains('.') {
            return Err(CrudError::bad_request(format!(
                "sort 不支持关联点分路径 `{}`",
                spec.field
            )));
        }
        let binding = R::resolve_field(&spec.field)
            .ok_or_else(|| CrudError::bad_request(format!("不允许按未知字段排序 `{}`", spec.field)))?;
        if binding.tenant_field {
            return Err(CrudError::bad_request(format!(
                "租户字段 `{}` 禁止出现在 sort 中",
                spec.field
            )));
        }
        let order = if spec.dir.eq_ignore_ascii_case("desc") {
            Order::Desc
        } else {
            Order::Asc
        };
        select = select.order_by(binding.column, order);
    }

    Ok(select)
}

/// 按 `PageJsonQuery` 执行过滤、排序与分页拉取。
pub async fn paginate_json_query<E, R, C>(
    select: Select<E>,
    db: &C,
    query: &PageJsonQuery,
) -> Result<PagedList<E::Model>, CrudError>
where
    E: EntityTrait,
    E::Model: Send + Sync,
    R: QueryFieldResolver<E::Column>,
    C: ConnectionTrait,
{
    let filtered = apply_json_query::<E, R>(select, &query.as_json_query())?;
    Ok(paginate_select(filtered, db, query.page_spec()).await?)
}

/// 按 `JsonQuery` 统计命中总条数。
pub async fn count_json_query<E, R, C>(
    select: Select<E>,
    db: &C,
    query: &JsonQuery,
) -> Result<u64, CrudError>
where
    E: EntityTrait,
    E::Model: Send + Sync,
    R: QueryFieldResolver<E::Column>,
    C: ConnectionTrait,
{
    let filtered = apply_json_query::<E, R>(select, query)?;
    Ok(filtered.count(db).await?)
}

/// 将 JSON 值解析为单个 [`Value`]（供生成代码的批量摘要加载器解析 `IN (...)` 参数复用）。
pub fn parse_json_value_for_kind(
    field: &str,
    kind: FieldKind,
    val: &serde_json::Value,
) -> Result<Value, CrudError> {
    parse_json_arg(field, kind, val)
}

#[derive(Default)]
struct IncludeTreeNode {
    children: BTreeMap<String, IncludeTreeNode>,
}

/// 按 `include` 路径集合（如 `["category", "category.kind"]`）逐跳批量加载关联实体摘要到 [`IncludedMap`]（零 N+1）。
///
/// - 仅当目标实体显式实现了 [`crate::DisplayName`] 时在摘要中写入 `"display_name"`；
/// - 若某跳后还有间接子跳，自动在该层摘要中附带下一跳外键（如 `"kind_id"`）供前端 O(1) 链式索引。
pub async fn load_included_relations(
    db: &DatabaseConnection,
    root_desc: &'static EntityQueryDescriptor,
    root_items: &[serde_json::Value],
    include_paths: &[String],
) -> Result<IncludedMap, CrudError> {
    if include_paths.is_empty() {
        return Ok(IncludedMap::new());
    }

    let mut tree = IncludeTreeNode::default();
    for raw in include_paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let segs: Vec<&str> = trimmed.split('.').collect();
        if segs.iter().any(|s| s.trim().is_empty()) {
            return Err(CrudError::bad_request(format!(
                "非法的 include 路径 `{trimmed}`"
            )));
        }
        if segs.len() > MAX_RELATION_DEPTH {
            return Err(CrudError::bad_request(format!(
                "include 路径 `{trimmed}` 超过最大允许深度（最多 {MAX_RELATION_DEPTH} 跳）"
            )));
        }
        let mut cur = &mut tree;
        for seg in segs {
            cur = cur.children.entry(seg.to_string()).or_default();
        }
    }

    // 即使 root_items 为空，仍先静态校验所有 include 路径是否合法
    validate_include_tree(root_desc, &tree, "")?;

    let mut included = IncludedMap::new();
    if root_items.is_empty() {
        return Ok(included);
    }

    load_include_level(db, root_desc, root_items, &tree, &mut included).await?;
    Ok(included)
}

fn validate_include_tree(
    parent_desc: &'static EntityQueryDescriptor,
    node: &IncludeTreeNode,
    prefix: &str,
) -> Result<(), CrudError> {
    for (rel_name, child) in &node.children {
        let full = if prefix.is_empty() {
            rel_name.clone()
        } else {
            format!("{prefix}.{rel_name}")
        };
        let edge = parent_desc
            .relations
            .iter()
            .find(|r| r.name == rel_name)
            .ok_or_else(|| {
                CrudError::bad_request(format!(
                    "实体 `{}` 不存在关联关系 `{rel_name}`（include `{full}`）",
                    parent_desc.domain
                ))
            })?;
        let target_desc = (edge.target_fn)();
        validate_include_tree(target_desc, child, &full)?;
    }
    Ok(())
}

fn load_include_level<'a>(
    db: &'a DatabaseConnection,
    parent_desc: &'static EntityQueryDescriptor,
    parent_records: &'a [serde_json::Value],
    node: &'a IncludeTreeNode,
    included: &'a mut IncludedMap,
) -> Pin<Box<dyn Future<Output = Result<(), CrudError>> + Send + 'a>> {
    Box::pin(async move {
        for (rel_name, child) in &node.children {
            let Some(edge) = parent_desc.relations.iter().find(|r| r.name == rel_name) else {
                continue;
            };
            let target_desc = (edge.target_fn)();
            let Some(loader) = target_desc.load_summaries_fn else {
                continue;
            };

            // 若有下一跳子 include，要求目标摘要保留下一跳外键列（以及 has_many 时保留匹配列）
            let mut extra_cols: Vec<&'static str> = Vec::new();
            if edge.kind == RelationKind::HasMany && edge.to_column != "id" {
                extra_cols.push(edge.to_column);
            }
            for child_rel_name in child.children.keys() {
                if let Some(child_edge) =
                    target_desc.relations.iter().find(|r| r.name == child_rel_name)
                {
                    if !extra_cols.contains(&child_edge.from_column) {
                        extra_cols.push(child_edge.from_column);
                    }
                }
            }

            // 收集当前层父记录中非空且去重的关联键值；
            // 若按主键 `id` 匹配且目标摘要已存在于 `included[domain]` 且包含全部所需 `extra_cols`，直接复用缓存跳过重复查库
            let mut seen_keys = BTreeSet::<String>::new();
            let mut unique_vals = Vec::<serde_json::Value>::new();
            let mut next_parents = Vec::<serde_json::Value>::new();
            let existing_domain_map = included.get(target_desc.domain);
            for rec in parent_records {
                if let Some(v) = rec.get(edge.from_column) {
                    if v.is_null() {
                        continue;
                    }
                    let key = match v {
                        serde_json::Value::String(s) if !s.trim().is_empty() => s.clone(),
                        serde_json::Value::Number(n) => n.to_string(),
                        _ => continue,
                    };
                    if !seen_keys.insert(key.clone()) {
                        continue;
                    }
                    if edge.to_column == "id" {
                        if let Some(cached) = existing_domain_map.and_then(|m| m.get(&key)) {
                            let has_all_extras = extra_cols.iter().all(|col| {
                                cached.as_object().is_some_and(|obj| obj.contains_key(*col))
                            });
                            if has_all_extras {
                                next_parents.push(cached.clone());
                                continue;
                            }
                        }
                    }
                    unique_vals.push(v.clone());
                }
            }

            if !unique_vals.is_empty() {
                let loaded = loader(db, edge.to_column, &unique_vals, &extra_cols).await?;
                let domain_map = included.entry(target_desc.domain.to_string()).or_default();
                for (pk_str, summary) in loaded {
                    if let Some(existing) = domain_map.get_mut(&pk_str) {
                        if let (Some(dst), Some(src)) =
                            (existing.as_object_mut(), summary.as_object())
                        {
                            for (k, v) in src {
                                dst.entry(k.clone()).or_insert_with(|| v.clone());
                            }
                        }
                        next_parents.push(existing.clone());
                    } else {
                        domain_map.insert(pk_str, summary.clone());
                        next_parents.push(summary);
                    }
                }
            }

            if !child.children.is_empty() && !next_parents.is_empty() {
                load_include_level(db, target_desc, &next_parents, child, included).await?;
            }
        }
        Ok(())
    })
}

/// 按 `JsonQuery` 判断是否存在命中记录。
pub async fn exists_json_query<E, R, C>(
    select: Select<E>,
    db: &C,
    query: &JsonQuery,
) -> Result<bool, CrudError>
where
    E: EntityTrait,
    E::Model: Send + Sync,
    R: QueryFieldResolver<E::Column>,
    C: ConnectionTrait,
{
    Ok(count_json_query::<E, R, C>(select, db, query).await? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::{DatabaseBackend, QueryTrait, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "books")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub title: String,
        pub price: f64,
        pub enabled: bool,
        pub tenant_id: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    struct BookResolver;
    impl QueryFieldResolver<Column> for BookResolver {
        fn resolve_field(name: &str) -> Option<QueryFieldBinding<Column>> {
            match name {
                "id" => Some(QueryFieldBinding {
                    column: Column::Id,
                    kind: FieldKind::Int,
                    tenant_field: false,
                }),
                "title" => Some(QueryFieldBinding {
                    column: Column::Title,
                    kind: FieldKind::String,
                    tenant_field: false,
                }),
                "price" => Some(QueryFieldBinding {
                    column: Column::Price,
                    kind: FieldKind::Float,
                    tenant_field: false,
                }),
                "enabled" => Some(QueryFieldBinding {
                    column: Column::Enabled,
                    kind: FieldKind::Bool,
                    tenant_field: false,
                }),
                "tenantId" | "tenant_id" => Some(QueryFieldBinding {
                    column: Column::TenantId,
                    kind: FieldKind::Int,
                    tenant_field: true,
                }),
                _ => None,
            }
        }
    }

    #[test]
    fn builds_sql_from_nested_and_or_not_and_sort() {
        let json = r#"{
            "filter": {
                "and": [
                    { "field": "title", "op": "contains", "args": ["Spring"] },
                    { "or": [
                        { "field": "price", "op": "between", "args": [10.0, 99.9] },
                        { "not": { "field": "enabled", "op": "eq", "args": [false] } }
                    ]},
                    { "field": "id", "op": "in", "args": [[1, 2, 3]] }
                ]
            },
            "sort": [
                { "field": "price", "dir": "desc" },
                { "field": "id", "dir": "asc" }
            ],
            "page": { "currentPage": 2, "pageSize": 15 }
        }"#;

        let q: PageJsonQuery = serde_json::from_str(json).expect("parse PageJsonQuery");
        assert_eq!(q.page_spec().page, 2);
        assert_eq!(q.page_spec().page_size, 15);

        let select = apply_json_query::<Entity, BookResolver>(Entity::find(), &q.as_json_query())
            .expect("apply");
        let sql = select.build(DatabaseBackend::Postgres).to_string();
        assert!(sql.contains("LIKE"));
        assert!(sql.contains("BETWEEN"));
        assert!(sql.contains("IN"));
        assert!(sql.contains("ORDER BY"));
        assert!(sql.contains("DESC"));
    }

    #[test]
    fn rejects_tenant_field_and_disallowed_ops() {
        let tenant_q: JsonQuery = serde_json::from_str(
            r#"{ "filter": { "field": "tenantId", "op": "eq", "args": [1] } }"#,
        )
        .unwrap();
        assert!(apply_json_query::<Entity, BookResolver>(Entity::find(), &tenant_q).is_err());

        let bad_op_q: JsonQuery = serde_json::from_str(
            r#"{ "filter": { "field": "title", "op": "between", "args": ["a", "z"] } }"#,
        )
        .unwrap();
        assert!(apply_json_query::<Entity, BookResolver>(Entity::find(), &bad_op_q).is_err());

        let bad_bool_q: JsonQuery = serde_json::from_str(
            r#"{ "filter": { "field": "enabled", "op": "in", "args": [true, false] } }"#,
        )
        .unwrap();
        assert!(apply_json_query::<Entity, BookResolver>(Entity::find(), &bad_bool_q).is_err());
    }

    #[test]
    fn hides_tenant_field_for_non_admin_and_omits_false_flag() {
        let meta = QueryMeta {
            domain: "book".to_string(),
            display_name: "图书".to_string(),
            route: Some("/api/book".to_string()),
            fields: vec![
                QueryFieldDef::new("title", Column::Title, FieldKind::String).to_meta(),
                QueryFieldDef::new("tenant_id", Column::TenantId, FieldKind::Int)
                    .tenant()
                    .to_meta(),
            ],
            relations: Vec::new(),
        };

        let non_admin = meta.clone().for_role(false);
        assert_eq!(non_admin.fields.len(), 1);
        assert_eq!(non_admin.fields[0].name, "title");
        let non_admin_json = serde_json::to_string(&non_admin).unwrap();
        assert!(!non_admin_json.contains("tenant_field"));
        assert!(!non_admin_json.contains("tenant_id"));

        let admin = meta.for_role(true);
        assert_eq!(admin.fields.len(), 2);
        let admin_json = serde_json::to_string(&admin).unwrap();
        assert!(admin_json.contains("\"tenant_id\""));
        assert!(!admin_json.contains("tenant_field"));
    }

    #[test]
    fn builds_multi_hop_relation_exists_sql() {
        static KIND_DESC: EntityQueryDescriptor = EntityQueryDescriptor {
            domain: "kind",
            table_name: "demo_kinds",
            has_soft_delete: true,
            fields: &[
                DynamicFieldDef {
                    name: "id",
                    kind: FieldKind::Int,
                    tenant_field: false,
                },
                DynamicFieldDef {
                    name: "name",
                    kind: FieldKind::String,
                    tenant_field: false,
                },
                DynamicFieldDef {
                    name: "tenant_id",
                    kind: FieldKind::Int,
                    tenant_field: true,
                },
            ],
            relations: &[],
            load_summaries_fn: None,
        };
        fn kind_desc() -> &'static EntityQueryDescriptor {
            &KIND_DESC
        }

        static CATEGORY_DESC: EntityQueryDescriptor = EntityQueryDescriptor {
            domain: "category",
            table_name: "demo_categories",
            has_soft_delete: true,
            fields: &[
                DynamicFieldDef {
                    name: "id",
                    kind: FieldKind::Int,
                    tenant_field: false,
                },
                DynamicFieldDef {
                    name: "name",
                    kind: FieldKind::String,
                    tenant_field: false,
                },
            ],
            relations: &[RelationEdge {
                name: "kind",
                kind: RelationKind::BelongsTo,
                from_column: "kind_id",
                to_column: "id",
                target_fn: kind_desc,
            }],
            load_summaries_fn: None,
        };
        fn category_desc() -> &'static EntityQueryDescriptor {
            &CATEGORY_DESC
        }

        static BOOK_DESC: EntityQueryDescriptor = EntityQueryDescriptor {
            domain: "book",
            table_name: "books",
            has_soft_delete: false,
            fields: &[DynamicFieldDef {
                name: "title",
                kind: FieldKind::String,
                tenant_field: false,
            }],
            relations: &[RelationEdge {
                name: "category",
                kind: RelationKind::BelongsTo,
                from_column: "category_id",
                to_column: "id",
                target_fn: category_desc,
            }],
            load_summaries_fn: None,
        };

        struct RelBookResolver;
        impl QueryFieldResolver<Column> for RelBookResolver {
            fn resolve_field(name: &str) -> Option<QueryFieldBinding<Column>> {
                BookResolver::resolve_field(name)
            }
            fn entity_descriptor() -> Option<&'static EntityQueryDescriptor> {
                Some(&BOOK_DESC)
            }
        }

        // 1 跳关联模糊查：category.name contains "Rust"
        let q1 = JsonQuery {
            filter: Some(FilterNode::leaf(
                "category.name",
                QueryOp::Contains,
                vec![serde_json::json!("Rust")],
            )),
            sort: vec![],
        };
        let sql1 = apply_json_query::<Entity, RelBookResolver>(Entity::find(), &q1)
            .unwrap()
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(sql1.contains("EXISTS"), "sql1: {sql1}");
        assert!(sql1.contains("\"demo_categories\" AS \"_r0\""), "sql1: {sql1}");
        assert!(sql1.contains("\"_r0\".\"deleted_at\" = 0"), "sql1: {sql1}");
        assert!(sql1.contains("\"_r0\".\"name\" LIKE '%Rust%'"), "sql1: {sql1}");

        // 2 跳多级关联：category.kind.name eq "Tech"
        let q2 = JsonQuery {
            filter: Some(FilterNode::leaf(
                "category.kind.name",
                QueryOp::Eq,
                vec![serde_json::json!("Tech")],
            )),
            sort: vec![],
        };
        let sql2 = apply_json_query::<Entity, RelBookResolver>(Entity::find(), &q2)
            .unwrap()
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(sql2.contains("\"demo_categories\" AS \"_r0\""), "sql2: {sql2}");
        assert!(sql2.contains("\"demo_kinds\" AS \"_r1\""), "sql2: {sql2}");
        assert!(sql2.contains("\"_r1\".\"id\" = \"_r0\".\"kind_id\""), "sql2: {sql2}");
        assert!(sql2.contains("\"_r1\".\"deleted_at\" = 0"), "sql2: {sql2}");
        assert!(sql2.contains("\"_r1\".\"name\" = 'Tech'"), "sql2: {sql2}");

        // 租户字段禁止过滤
        let bad_tenant = JsonQuery {
            filter: Some(FilterNode::leaf(
                "category.kind.tenant_id",
                QueryOp::Eq,
                vec![serde_json::json!(1)],
            )),
            sort: vec![],
        };
        assert!(apply_json_query::<Entity, RelBookResolver>(Entity::find(), &bad_tenant).is_err());

        // 未知关系报错
        let bad_rel = JsonQuery {
            filter: Some(FilterNode::leaf(
                "unknown.name",
                QueryOp::Eq,
                vec![serde_json::json!("x")],
            )),
            sort: vec![],
        };
        assert!(apply_json_query::<Entity, RelBookResolver>(Entity::find(), &bad_rel).is_err());
    }

    fn block_on_ready<F: Future>(fut: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        const VTABLE: RawWakerVTable = RawWakerVTable::new(
            |p| RawWaker::new(p, &VTABLE),
            |_| {},
            |_| {},
            |_| {},
        );
        // SAFETY: noop waker for immediately-ready test futures.
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut fut = std::pin::pin!(fut);
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("unexpected Pending in unit test"),
        }
    }

    #[test]
    fn loads_direct_and_indirect_included_summaries_and_strict_display_name() {
        struct WithDisplay {
            title: String,
        }
        impl crate::DisplayName for WithDisplay {
            fn display_name(&self) -> &str {
                &self.title
            }
        }
        struct WithoutDisplay {
            #[allow(dead_code)]
            name: String,
        }

        let a = WithDisplay {
            title: "Rust 编程之道".into(),
        };
        let b = WithoutDisplay {
            name: "ShouldNotLeak".into(),
        };
        assert_eq!(
            (&DisplayNameProbe(&a)).try_display_name(),
            Some("Rust 编程之道")
        );
        assert_eq!((&DisplayNameProbe(&b)).try_display_name(), None);

        fn load_kind<'a>(
            _db: &'a DatabaseConnection,
            _match_col: &'a str,
            vals: &'a [serde_json::Value],
            _extra: &'a [&'static str],
        ) -> Pin<
            Box<
                dyn Future<Output = Result<Vec<(String, serde_json::Value)>, CrudError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async move {
                assert_eq!(vals, &[serde_json::json!("k1")]);
                Ok(vec![(
                    "k1".to_string(),
                    serde_json::json!({ "id": "k1", "display_name": "技术" }),
                )])
            })
        }

        fn load_cat<'a>(
            _db: &'a DatabaseConnection,
            _match_col: &'a str,
            vals: &'a [serde_json::Value],
            extra: &'a [&'static str],
        ) -> Pin<
            Box<
                dyn Future<Output = Result<Vec<(String, serde_json::Value)>, CrudError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async move {
                // 两本书共用 c1，应自动去重为 1 个值，且因存在子跳 category.kind 而请求保留 kind_id
                assert_eq!(vals, &[serde_json::json!("c1")]);
                assert!(extra.contains(&"kind_id"));
                Ok(vec![(
                    "c1".to_string(),
                    serde_json::json!({ "id": "c1", "display_name": "Rust 与系统编程", "kind_id": "k1" }),
                )])
            })
        }

        static K_DESC: EntityQueryDescriptor = EntityQueryDescriptor {
            domain: "kind",
            table_name: "demo_kinds",
            has_soft_delete: true,
            fields: &[],
            relations: &[],
            load_summaries_fn: Some(load_kind),
        };
        fn k_fn() -> &'static EntityQueryDescriptor {
            &K_DESC
        }

        static C_DESC: EntityQueryDescriptor = EntityQueryDescriptor {
            domain: "category",
            table_name: "demo_categories",
            has_soft_delete: true,
            fields: &[],
            relations: &[RelationEdge {
                name: "kind",
                kind: RelationKind::BelongsTo,
                from_column: "kind_id",
                to_column: "id",
                target_fn: k_fn,
            }],
            load_summaries_fn: Some(load_cat),
        };
        fn c_fn() -> &'static EntityQueryDescriptor {
            &C_DESC
        }

        static B_DESC: EntityQueryDescriptor = EntityQueryDescriptor {
            domain: "book",
            table_name: "demo_books",
            has_soft_delete: true,
            fields: &[],
            relations: &[RelationEdge {
                name: "category",
                kind: RelationKind::BelongsTo,
                from_column: "category_id",
                to_column: "id",
                target_fn: c_fn,
            }],
            load_summaries_fn: None,
        };

        let db = DatabaseConnection::default();
        let items = vec![
            serde_json::json!({ "id": "b1", "category_id": "c1" }),
            serde_json::json!({ "id": "b2", "category_id": "c1" }),
        ];
        let included = block_on_ready(load_included_relations(
            &db,
            &B_DESC,
            &items,
            &["category".into(), "category.kind".into()],
        ))
        .unwrap();

        assert_eq!(
            included["category"]["c1"]["display_name"],
            serde_json::json!("Rust 与系统编程")
        );
        assert_eq!(included["category"]["c1"]["kind_id"], serde_json::json!("k1"));
        assert_eq!(included["kind"]["k1"]["display_name"], serde_json::json!("技术"));

        // 非法 include 路径报错
        assert!(block_on_ready(load_included_relations(
            &db,
            &B_DESC,
            &items,
            &["category.nope".into()]
        ))
        .is_err());
    }
}
