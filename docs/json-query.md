# JsonQuery 使用说明（`flystem-crud-rs`）

本协议与 Java 侧 `flystem-spring-crud`（`flystem-spring-crud-api/docs/json-query.md`）保持**完全一致的 JSON 线协议**，由 `flystem-seaorm-core::query` 提供运行期校验与 SeaORM `Select` 编译，并由 `flystem-codegen` 为每个标注 `#[flystem_crud]` 的实体自动生成字段白名单、操作符约束、HTTP 端点与 FFI 分发动作。

> 若后续需要建立跨 Java / Rust 的单一规范真相源（SSOT），建议收敛到 `flystem-codegen/docs/json-query-protocol.md`，各语言仓仅保留对应语言的接入说明与示例。

---

## 核心类型

| 类型（`flystem_seaorm_core::query`） | 用途 |
|---|---|
| `JsonQuery` | `filter` + `sort`（`POST .../count`、`POST .../exists`） |
| `PageJsonQuery` | `filter` + `sort` + `page`（`POST .../page`、`POST .../list`） |
| `QueryMeta` | `GET .../_meta` 或聚合 `GET /api/_meta` 返回字段名、类型、列名、路由、租户标记与允许操作符白名单 |

---

## 请求体形状

```json
{
  "filter": {
    "and": [
      { "field": "title", "op": "contains", "args": ["Spring"] },
      {
        "or": [
          { "field": "price", "op": "between", "args": [10.0, 99.9] },
          { "not": { "field": "enabled", "op": "eq", "args": [false] } }
        ]
      }
    ]
  },
  "sort": [
    { "field": "createdAt", "dir": "desc" },
    { "field": "id", "dir": "asc" }
  ],
  "page": { "currentPage": 1, "pageSize": 20 }
}
```

- `filter` / `sort` / `page` 均可省略；
- `field` 同时兼容 **`camelCase`**（与 Java 端一致，如 `createdAt`）与 **`snake_case`**（Rust 原生字段名，如 `created_at`）；
- `page` 同时兼容 `{ "currentPage": 1, "pageSize": 20 }` 与 `{ "page": 1, "page_size": 20 }`，`currentPage` 从 1 开始，`pageSize` 自动限幅到 `1..=200`；
- 非法字段、租户字段（`tenant_id` 或标注 `#[flystem_crud(tenant)]`）、不允许的操作符、参数类型/个数不匹配，统一返回 `CrudError::BadRequest`（Axum 映射为 HTTP `400`，FFI 返回 `code = "BAD_REQUEST"`）。

---

## 过滤树 `filter`

每个节点**严格匹配**以下四种形态之一（禁止混写多键）：

| 形态 | JSON | 含义 |
|---|---|---|
| 与 | `{ "and": [ … ] }` | 全部成立（至少 1 个子节点） |
| 或 | `{ "or": [ … ] }` | 至少 1 个成立（至少 1 个子节点） |
| 非 | `{ "not": { … } }` | 内层条件取反 |
| 叶子 | `{ "field", "op", "args" }` | 单字段谓词 |

---

## 操作符白名单（按 `FieldKind`）

| 类型族 | 允许的 `op` |
|---|---|
| `Bool` | `is_null` `is_not_null` `eq` `ne` |
| `String` | `is_null` `is_not_null` `eq` `ne` `in` `not_in` `contains` `starts_with` `ends_with` |
| `Int` / `Float` / `DateTimeUtc` / `DateTimeNaive` / `Date` / `Time` | `is_null` `is_not_null` `eq` `ne` `in` `not_in` `gt` `gte` `lt` `lte` `between` |
| `Uuid` / `Other` | `is_null` `is_not_null` `eq` `ne` `in` `not_in` |

参数个数规则：
- `is_null` / `is_not_null`：不接受参数（可省略 `args`）
- `eq` `ne` `gt` `gte` `lt` `lte` `contains` `starts_with` `ends_with`：`[v]`
- `between`：`[from, to]`
- `in` / `not_in`：`[v1, v2, …]` 或单层嵌套 `[[v1, v2, …]]`
- 故意不暴露原始 `like`，避免客户端与持久层双重拼接 `%`。

---

## 端点与 FFI 动作对照

以实体路由 `/api/templates`（实体模块名 `template`）为例：

| 操作 | Axum HTTP 端点 | FFI `action` | 请求体 | 返回体 |
|---|---|---|---|---|
| 分页查询 | `POST /api/templates/page` | `"page"` / `"query"` | `PageJsonQuery` | `PagedList<Model>` |
| 列表查询 | `POST /api/templates/list` | `"list_query"` | `PageJsonQuery` | `Vec<Model>` |
| 计数 | `POST /api/templates/count` | `"count"` | `JsonQuery` | `u64` |
| 存在性 | `POST /api/templates/exists` | `"exists"` | `JsonQuery` | `bool` |
| 单实体元信息 | `GET /api/templates/_meta` | `"meta"` | 无 | `QueryMeta` |
| 聚合元信息 | `GET /api/_meta`（可用 `--meta-route` 覆盖） | `entity="*"`, `action="meta"` | 无 | `Vec<QueryMeta>`（Axum 侧按当前用户 `:read` 权限自动过滤） |
| 兼容旧分页 | `GET /api/templates?page=1&page_size=20` | `"list"` | Query 参数 | `PagedList<Model>` |

---

## 与 Java 侧差异说明

- **关联下钻（点分路径如 `author.name`）**：当前 Rust 首期聚焦本表字段过滤与排序；传入点分路径会明确返回 `400 BadRequest`（`relations` 当前为空数组），待后续在 `#[flystem_crud]` 中补充 `@Link` 等价关联声明后再开放相关 `EXISTS` 下钻。
- **租户字段保护**：实体中名为 `tenant_id` 或标注 `#[flystem_crud(tenant)]` 的字段会被标记为 `tenantField = true`，禁止出现在 `filter` 与 `sort` 中。
