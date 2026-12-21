//! 跨语言统一 `JsonQuery` 过滤树、排序、分页与 `QueryMeta` 引擎。
//!
//! 线协议与 `flystem-spring-crud`（`json-query.md`）保持完全一致：
//! - `filter`：`{ "and": [...] }` / `{ "or": [...] }` / `{ "not": {...} }` / `{ "field", "op", "args" }`
//! - `sort`：`[{ "field": "createdAt", "dir": "desc" }]`
//! - `page`：`{ "currentPage": 1, "pageSize": 20 }`（同时兼容 `page` / `page_size`）
//! - 操作符白名单按字段类型族校验，故意不暴露原始 `like`（使用 `contains` / `starts_with` / `ends_with`）
//! - 租户字段禁止出现在 `filter` / `sort` 中，违规统一返回 `CrudError::BadRequest`

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, EntityTrait, Order, PaginatorTrait, QueryFilter,
    QueryOrder, Select, Value, sea_query::SimpleExpr,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::crud::{CrudError, PageSpec, PagedList, paginate_select};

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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct JsonQuery {
    #[serde(default)]
    pub filter: Option<FilterNode>,
    #[serde(default)]
    pub sort: Vec<SortSpec>,
}

/// 供 `PAGE` / `LIST` 使用的分页查询条件（`filter` + `sort` + `page`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PageJsonQuery {
    #[serde(default)]
    pub filter: Option<FilterNode>,
    #[serde(default)]
    pub sort: Vec<SortSpec>,
    #[serde(default)]
    pub page: Option<QueryPage>,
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

/// 排序项。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SortSpec {
    pub field: String,
    #[serde(default = "default_sort_dir")]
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

/// `GET .../_meta` 或聚合 `GET /api/_meta` 返回的实体查询元信息（统一 `snake_case`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct QueryMeta {
    pub domain: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    pub fields: Vec<QueryFieldMeta>,
    pub relations: Vec<serde_json::Value>,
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
        return Err(CrudError::bad_request(format!(
            "当前实体尚未配置关联下钻路径 `{field}`"
        )));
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
}
