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

## Verification

```bash
cargo check --workspace
cargo test --workspace
```
