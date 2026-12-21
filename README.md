# flystem-crud-rs

Entity-First SeaORM core traits, proc-macros, multi-target CRUD codegen, and dual-mode deployment runtime (Standalone Axum Service + Java Spring Boot FFI Starter).

## 核心交付模式（当前必须同时实现的两种模式）

所有基于 `flystem-crud-rs` 构建的领域模块（Entity + Repo + Service）必须同时支持以下两种模式，并严格遵守“**业务逻辑只在 `service` 层、`axum` 仅做薄 HTTP 转发、FFI 不暴露 `repo` 层**”的分层约束（完整架构、配置与打包规范见 [docs/deployment-modes.md](docs/deployment-modes.md)）：

1. **模式 1：独立 Axum 服务（Standalone Rust Axum Service）**
   - 直接以独立 Rust 进程/容器运行，使用 `flystem-axum` + `flystem-auth` + 原生 SeaORM `sqlx` 驱动（PostgreSQL / SQLite / MySQL），自动汇聚 CRUD 路由、`_meta`、OpenAPI/Swagger 与 SPA 静态托管。
   - 示例：`examples/axum-auth-demo`、`examples/axum-sqlite-demo`、`examples/multi-crate-demo`。
2. **模式 2：`ffi-spring-boot-starter`（集中 `nativeLib` + 分模块 JAR）**
   - 将多个独立 Rust 领域模块内嵌进 Java 21 / Spring Boot 3 进程运行，**全局共享唯一的 `flystem-native-host`（`dylib`）实现 1 份 `axum` + 1 个 `tokio` 运行时零重复**，并通过 `rust-toolchain.toml` + 统一 `Cargo.lock` + 启动期 `ABI_FINGERPRINT` 强校验杜绝版本漂移。
   - **集中原生库 + 分模块 JAR**：1 个全局 `flystem-native-host-bundle` JAR 集中承载宿主库、`std-*` 与全部插件 `.dll/.so`；各业务子模块通过 `java_starter = true` + `java_native_external = true` 自动生成独立的纯 Java Spring Boot Starter JAR（含强类型 `*Client`、自定义 `#[flystem_ffi]` Service 方法与 `FlystemFfiModule`）。
   - **双通道协同**：Web 请求经唯一 `FlystemFfiHttpForwardFilter` + `FlystemFfiModuleRegistry` 直通各插件进程内 `axum::Router`（由 SeaORM 自主控制事务）；Java `@Service` 注入 `*Client` 直达 Rust `service` 层（自动参与 Spring `@Transactional` / `TransactionTemplate` / 自定义手动事务，并以 JDBC `Savepoint` 支持嵌套局部回滚）。
   - 示例：`examples/java-springboot-ffi-demo`。

## 编程智能体 Skills（`.agents/skills/`）

本仓库内置了面向 Antigravity 及标准 `.agents/skills/` 编程智能体的 3 个渐进式 Skill，可让智能体自动理解并按规范集成上述两种必选模式：

- `flystem-crud-dual-mode`（[`.agents/skills/flystem-crud-dual-mode/SKILL.md`](.agents/skills/flystem-crud-dual-mode/SKILL.md)）：双模式总架构约束、分层铁律与模式路由；
- `flystem-axum-standalone`（[`.agents/skills/flystem-axum-standalone/SKILL.md`](.agents/skills/flystem-axum-standalone/SKILL.md)）：模式 1 独立 Axum 服务接入与验证手册；
- `flystem-ffi-springboot`（[`.agents/skills/flystem-ffi-springboot/SKILL.md`](.agents/skills/flystem-ffi-springboot/SKILL.md)）：模式 2 `ffi-spring-boot-starter`（集中 `nativeLib` + 分模块 JAR + 共享 `flystem-native-host`）完整接入与验证手册。

当业务仓库以子模块引入 `libs/flystem-crud-rs` 时，可在业务仓库根目录通过 `.agents/skills.json` 直接挂载这三个 Skill，让智能体在业务仓中自动生效。

## Crates & Java Modules

- `crates/flystem-seaorm-core`: Shared SeaORM audit & optimistic-locking traits (`BaseEntity`, `TenantScoped`, `LinkEntity`, `TimestampedEntity`, `AppendEntity`), compile-time typed `UserId` / `TenantId` (`user-id-i64` / `user-id-string`, `tenant-id-i64` / `tenant-id-string`), `DatabaseConfig`, `JsonQuery` / `QueryMeta`, and generic CRUD helpers.
- `crates/flystem-seaorm-macros`: Proc-macro helpers (`#[entity_base]`, `#[entity(extends(...), prefix_env = "...")]`, `#[table_prefix]`, `#[flystem_ffi]`) compatible with SeaORM 2 `#[sea_orm::model]`.
- `crates/flystem-codegen` & `crates/flystem-codegen-build`: Zero-boilerplate `build.rs` AST codegen for Rust multi-target CRUD (`axum` + `ffi`), custom `#[flystem_ffi]` Service methods, and dual Maven/Gradle Java 21 Spring Boot Starters.
- `crates/flystem-ffi`: C ABI FFI runtime (`execute_ffi_call`, `execute_http_call`), SeaORM `ProxyDatabase` JDBC callback bridge (zero native DB drivers), strongly-typed `FfiAuthContext`, and managed Tokio runtime with thread-budget callbacks.
- `crates/flystem-native-host`: Shared Rust `dylib` host providing a single `axum` + `tokio` + `sea-orm` + `flystem-ffi` runtime and compile-time `ABI_FINGERPRINT` for independent FFI plugin modules.
- `crates/flystem-config`: Lightweight generic TOML config loader (`load_toml_file`, `load_or_default`, `DEFAULT_CONFIG_ENV`) with `defaults < config.toml < env` precedence (each module defines its own `*Config` struct).
- `crates/flystem-auth`: Entity-First auth entities + Argon2id hashing, `AuthConfig`/`AuthSecurityPolicy` & framework-agnostic auth/RBAC service, supporting **PostgreSQL / SQLite / MySQL** via Cargo features (`postgres`, `sqlite`, `mysql`, all enabled by default).
- `crates/flystem-storage`: Unified Local & S3-compatible object storage (`object_store`), `sys_files` / `sys_file_refs` reference tracking (`FileRefOwner`, `save_with_refs`, `delete_with_refs`), `RetentionPolicy` (`auto_gc` / `permanent`), race-safe GC, and `StorageConfig`.
- `crates/flystem-system`: Common admin-backend modules (`dict`, `setting` with optional AES-256-GCM encryption & API masking, `audit`, `menu`, `notice`, plus `seed_builtin_permissions` and `SystemConfig`), individually feature-gated.
- `crates/flystem-axum`: Axum 0.8 adapters (`ServerConfig`, `ApiError`, `PageQuery`/`PageResponse`, `auth`, `storage`, `system`, `audit_middleware`, and `spa` static-files fallback).
- `java/flystem-ffi-core` & `java/flystem-ffi-spring-boot-starter`: Reusable Java 21 JNA bridge (`FlystemFfiBridge` with JDBC `Savepoint` nested tx), `FlystemFfiHostManager` (ABI fingerprint fail-fast), `FlystemFfiModuleRegistry`, `FlystemFfiHttpForwardFilter`, `FlystemFfiUiConfigurer`, and reflection-free Spring Security / Servlet `FfiUserPrincipal` integration.

## 集成方式

### 1. 集成开发阶段（推荐：Git Submodule，统一放置于 `libs/flystem-crud-rs`）

当 `flystem-crud-rs` 仍在演进、需要与业务仓库联动修改和调试时，建议作为 Git 子模块统一挂到业务仓库的 `libs/flystem-crud-rs` 目录（避免使用仅表达 Git 机制的 `submodules/` 目录名）：

```bash
# 在业务仓库根目录添加子模块
git submodule add https://github.com/moweilin/flystem-crud-rs.git libs/flystem-crud-rs
```

在业务仓库根 `Cargo.toml` 中排除嵌套 workspace 并配置本地路径依赖：

```toml
[workspace]
exclude = [
    "libs/flystem-crud-rs",
]

[workspace.dependencies]
flystem-seaorm-core = { path = "libs/flystem-crud-rs/crates/flystem-seaorm-core" }
flystem-seaorm-macros = { path = "libs/flystem-crud-rs/crates/flystem-seaorm-macros" }
flystem-auth = { path = "libs/flystem-crud-rs/crates/flystem-auth" }
flystem-axum = { path = "libs/flystem-crud-rs/crates/flystem-axum" }
flystem-config = { path = "libs/flystem-crud-rs/crates/flystem-config" }
# 若只需单一数据库驱动，可关闭默认 feature 按需启用：
# flystem-auth = { path = "libs/flystem-crud-rs/crates/flystem-auth", default-features = false, features = ["postgres"] }
```

协作与提交约定：
- 克隆业务仓库时带子模块：`git clone --recurse-submodules <repo-url>`（或后续执行 `git submodule update --init --recursive`）。
- 若在 `libs/flystem-crud-rs` 内有修改，先在子模块目录提交并推送到上游，再在业务仓库提交子模块指针更新：
  ```bash
  cd libs/flystem-crud-rs
  git checkout main
  git add -A && git commit -m "..." && git push origin main
  cd ../..
  git add libs/flystem-crud-rs && git commit -m "chore: bump flystem-crud-rs"
  ```
- 若使用 Docker 构建，记得在 `Dockerfile` 中同步拷贝 `COPY libs ./libs`。

### 2. 成熟稳定后（Git / Registry 依赖）

待 API 稳定并打 tag 后，业务仓库可直接切换为远程依赖（建议锁定 `tag` 或 `rev`）：

```toml
[workspace.dependencies]
flystem-seaorm-core = { git = "https://github.com/moweilin/flystem-crud-rs.git", tag = "v0.1.0" }
flystem-seaorm-macros = { git = "https://github.com/moweilin/flystem-crud-rs.git", tag = "v0.1.0" }
flystem-auth = { git = "https://github.com/moweilin/flystem-crud-rs.git", tag = "v0.1.0" }
flystem-axum = { git = "https://github.com/moweilin/flystem-crud-rs.git", tag = "v0.1.0" }
flystem-config = { git = "https://github.com/moweilin/flystem-crud-rs.git", tag = "v0.1.0" }
```

## 实体基类宏（`#[entity]` 与 `#[entity_base]`）

`flystem-seaorm-macros` 提供类似 Java 抽象基类继承的声明式体验，自动展开 `#[sea_orm::model]`：

- **内置基类**：`BaseEntity`（审计四列 + `version`）、`LinkEntity`（`created_at/created_by`）、`TimestampedEntity`（`created_at/updated_at`）、`AppendEntity`（`created_at`），以及原子能力 `CreatedAt`/`CreatedBy`/`UpdatedAt`/`UpdatedBy`/`Versioned`。
- **用户自定义抽象基类（`#[entity_base]`）**：直接标在普通 Rust `struct` 上。注意原 `struct` 仅作字段声明模板，**展开后不再存在同名具体 `struct`**（不可直接构造实例），而是自动生成：
  1. **同名 `trait MyBase`**（含各字段 `<field>(&self) -> &T` getter 与 `set_<field>(&mut self, value: T)` setter）；
  2. **配套 `trait MyBaseActive`**（面向 SeaORM `ActiveModel`，含 `set_<field>(&mut self, value: T)` 局部赋值 `ActiveValue::Set(value)`）；
  3. 编译期字段注入宏（`#[entity(extends(MyBase))]` 自动注入字段并实现 `MyBase` 与 `MyBaseActive`）：

```rust
#[flystem_seaorm_macros::entity_base]
pub struct TenantBaseEntity {
    #[sea_orm(indexed)]
    pub tenant_id: Uuid,
    #[sea_orm(default_value = 0)]
    pub deleted_at: i64,
}

#[flystem_seaorm_macros::entity(
    extends(BaseEntity, TenantBaseEntity),
    prefix_env = "APP_TABLE_PREFIX"
)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub title: String,
}

// 业务函数可直接以自定义基类 trait 作为参数约束（静态泛型或 &mut dyn 多态）
fn update_tenant<T: TenantBaseEntity>(entity: &mut T, tid: Uuid) {
    entity.set_tenant_id(tid);
}
// 写库局部更新可直接约束 ActiveModel 配套 trait
fn stamp_active_tenant<A: TenantBaseEntityActive>(active: &mut A, tid: Uuid) {
    active.set_tenant_id(tid);
}
```

## Verification

```bash
cargo check --workspace
cargo test --workspace
```
