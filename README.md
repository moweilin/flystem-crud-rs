# flystem-crud-rs

Entity-First SeaORM core traits, proc-macros, and auth entities extracted for shared multi-project reuse.

## Crates

- `crates/flystem-seaorm-core`: Shared SeaORM audit & optimistic-locking traits (`BaseEntity`, `LinkEntity`, `TimestampedEntity`, `AppendEntity`, `CreatedAt`, `CreatedBy`, `UpdatedAt`, `UpdatedBy`, `Versioned`), `DatabaseConfig`, and generic CRUD helpers (`crud::paginate_select`, `not_deleted`, optimistic-locking).
- `crates/flystem-seaorm-macros`: Proc-macro helpers (`#[entity_base]`, `#[entity(extends(...), prefix_env = "...")]`, `#[table_prefix]`) compatible with SeaORM 2 `#[sea_orm::model]`.
- `crates/flystem-config`: Lightweight generic TOML config loader (`load_toml_file`, `load_or_default`, `DEFAULT_CONFIG_ENV`) with `defaults < config.toml < env` precedence (each module defines its own `*Config` struct).
- `crates/flystem-auth`: Entity-First auth entities + Argon2id hashing, `AuthConfig`/`AuthSecurityPolicy` & framework-agnostic auth/RBAC service, supporting **PostgreSQL / SQLite / MySQL** via Cargo features (`postgres`, `sqlite`, `mysql`, all enabled by default).
- `crates/flystem-storage`: Unified Local & S3-compatible object storage (`object_store`), `sys_files` / `sys_file_refs` reference tracking (`FileRefOwner`, `save_with_refs`, `delete_with_refs`), `RetentionPolicy` (`auto_gc` / `permanent`), race-safe GC, and `StorageConfig`.
- `crates/flystem-system`: Common admin-backend modules (`dict`, `setting` with optional AES-256-GCM encryption & API masking, `audit`, `menu`, `notice`, plus `seed_builtin_permissions` and `SystemConfig`), individually feature-gated.
- `crates/flystem-axum`: Axum 0.8 adapters (`ServerConfig`, `ApiError`, `PageQuery`/`PageResponse`, `auth`, `storage`, `system`, `audit_middleware`, and `spa` static-files fallback).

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
