# `axum-auth-demo`（`flystem-auth` 认证 + RBAC 权限保护示例）

在 `flystem-example-catalog` 共享库（`examples/common/catalog`）基础上启用 `flystem-auth` 本地认证与 RBAC 细粒度权限校验：
- 直接复用共享库中的 `book` 实体（标注 `perm = "demo:book"`），因本应用开启 `[auth] required = true`，`CrudAuth` 自动执行 `demo:book:read` / `demo:book:write` 权限拦截、操作人审计列（`created_by` / `updated_by`）回填及 OpenAPI `bearer_auth` 安全声明；
- 启动期通过 `FlystemApp::with_init` 自动调用 `flystem_auth::seed_builtin_roles`、`bootstrap_admin` 与 `service::create_user` 预置两个演示账号：
  - **管理员**：`admin` / `Flystem@2026!`（角色 `admin`，拥有 `*` 全部权限）
  - **只读用户**：`reader` / `BookView@2026!`（角色 `book_reader`，仅 `demo:book:read`）

## 启动方式

```powershell
cd libs/flystem-crud-rs/examples/axum-auth-demo
cargo run
```

启动后访问：
- Swagger UI：`http://127.0.0.1:3002/api/_docs`（右上角 Authorize 填入登录后获取的 Bearer Token）
- 登录：`POST http://127.0.0.1:3002/api/auth/login`
- 当前用户：`GET http://127.0.0.1:3002/api/auth/me`
- 登出：`POST http://127.0.0.1:3002/api/auth/logout`
- 用户管理（仅 admin）：`GET/POST http://127.0.0.1:3002/api/auth/users`
- 角色列表：`GET http://127.0.0.1:3002/api/auth/roles`
- 图书 CRUD（需 `demo:book:read` / `demo:book:write`）：`http://127.0.0.1:3002/api/book`
