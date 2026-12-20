# `multi-crate-demo`（多 Crate 跨模块自注册示例）

演示将不同业务领域的实体拆分到独立 crate，由一个极简启动应用 `demo-app` 自动汇聚路由、建表、聚合 `/_meta` 与 Swagger UI，无需在主应用中逐一手动注册：

```text
multi-crate-demo/
├── demo-catalog/   # 图书域 crate（domain = "book"）→ 自动生成 src/crud/book/
├── demo-member/    # 会员域 crate（domain = "member"）→ 自动生成 src/crud/member/
└── demo-app/       # 极简启动 crate（零实体、零 build.rs，自动汇聚所有领域）
```

## 启动方式

```powershell
cd libs/flystem-crud-rs/examples/multi-crate-demo/demo-app
cargo run
```

启动后访问：
- Swagger UI：`http://127.0.0.1:3001/api/_docs`
- OpenAPI JSON：`http://127.0.0.1:3001/api/_openapi.json`
- 跨 Crate 聚合元信息：`http://127.0.0.1:3001/api/_meta`（自动包含 `book` 与 `member`）
- 图书 CRUD：`http://127.0.0.1:3001/api/book`
- 会员 CRUD：`http://127.0.0.1:3001/api/member`
