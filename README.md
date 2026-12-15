# flystem-crud-rs

Entity-First SeaORM core traits, proc-macros, and auth entities extracted for shared multi-project reuse.

## Crates

- `crates/seaorm-core`: Shared SeaORM audit & optimistic-locking traits (`CreatedAt`, `CreatedBy`, `UpdatedAt`, `UpdatedBy`, `Versioned`, `BaseModel`).
- `crates/seaorm-macros`: Proc-macro helpers (`#[base_model]`, `#[table_prefix]`) compatible with SeaORM 2 `#[sea_orm::model]`.
- `crates/auth`: Entity-First auth entities (user, role, group, permission, session, OAuth2/OIDC provider & identity, login audit) + Argon2id hashing & password policy, supporting **PostgreSQL / SQLite / MySQL** via Cargo features (`postgres`, `sqlite`, `mysql`, all enabled by default).

## Verification

```bash
cargo check --workspace
cargo test --workspace
```
