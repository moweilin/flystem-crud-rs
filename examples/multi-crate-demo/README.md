# `multi-crate-demo`（多 Crate 跨模块自注册 + 跨 Crate 关联示例）

演示将不同业务领域的实体拆分到独立 crate，并展示**跨 crate 的 SeaORM 2 `Relation` 联查**与零样板自注册汇聚：

```text
examples/
├── common/catalog/     # 共享图书领域库（flystem-example-catalog，domain = "book", perm = "demo:book"）
└── multi-crate-demo/
    ├── demo-member/    # 会员域 crate（domain = "member", "borrow_record"）→ 自动生成 src/crud/
    │                   #   - borrow_record 含同 crate 关联 BelongsTo<member::Entity>
    │                   #   - borrow_record 含跨 crate 关联 BelongsTo<flystem_example_catalog::entity::book::Entity>
    │                   #   - relation_api 提供跨 crate JOIN 查询：GET /api/member/{id}/borrowed-books
    └── demo-app/       # 极简启动 crate（零实体、零 build.rs，[auth] required = false 自动放行）
```

## 启动方式

```powershell
cd libs/flystem-crud-rs/examples/multi-crate-demo/demo-app
cargo run
```

启动后访问：
- Swagger UI：`http://127.0.0.1:3001/api/_docs`
- OpenAPI JSON：`http://127.0.0.1:3001/api/_openapi.json`
- 跨 Crate 聚合元信息：`http://127.0.0.1:3001/api/_meta`（自动包含 `book`、`borrow_record`、`member`）
- 图书 CRUD：`http://127.0.0.1:3001/api/book`
- 会员 CRUD：`http://127.0.0.1:3001/api/member`
- 借阅记录 CRUD：`http://127.0.0.1:3001/api/borrow_record`
- 跨 Crate 关联联查：`GET http://127.0.0.1:3001/api/member/{id}/borrowed-books`
