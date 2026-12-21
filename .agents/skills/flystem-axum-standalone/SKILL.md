---
name: flystem-axum-standalone
description: >-
  Step-by-step runbook for Mode 1: integrating `flystem-crud-rs` domain crates into a
  Standalone Rust Axum 0.8 HTTP service with native SeaORM SQLx drivers, `flystem-auth` RBAC,
  auto-registered CRUD routes, OpenAPI/Swagger, and SPA static hosting.
  Use when building or modifying a standalone Rust backend service using `flystem-crud-rs`.
---

# Mode 1: Standalone Rust Axum Service Integration

Use this workflow to run `flystem-crud-rs` domain modules as an independent Rust Axum 0.8 service.

## Steps

### 1. Configure the Standalone App Crate (`Cargo.toml`)
- Depend on `flystem-axum`, `flystem-auth` (if RBAC enabled), `flystem-config`, `flystem-seaorm-core`, and your shared domain crates with `features = ["axum", "openapi", "<db-driver>"]` (e.g., `postgres`, `sqlite`, or `mysql`).
- Do **NOT** enable `ffi` feature on the standalone binary crate.
- If the project uses non-UUID user/tenant IDs, enable the corresponding feature on `flystem-seaorm-core` (e.g., `user-id-i64`, `user-id-string`, `tenant-id-i64`, `tenant-id-string`).

### 2. Wire Auto-Generated CRUD & Custom Service Routes
- Each domain crate with `targets = ["axum", "ffi"]` (or `["axum"]`) automatically registers its generated CRUD handlers and `_meta` into `flystem_axum::registry`.
- Keep all business logic in `service` modules. Any custom Axum handler MUST be a thin wrapper:
  ```rust
  async fn handle_custom(
      State(state): State<AppState>,
      auth: CrudAuth,
      Json(req): Json<MyReq>,
  ) -> Result<Json<MyResp>, ApiError> {
      auth.require_permission("domain:item:write")?;
      let actor = auth.actor_id().and_then(flystem_seaorm_core::user_id_from_uuid);
      let res = crate::service::my_op(&state.db, req, actor).await?;
      Ok(Json(res))
  }
  ```

### 3. Bootstrap Axum Server & Entity-First Schema Sync
- Load config via `flystem-config` (`defaults < config.toml < env`).
- Connect native SeaORM `DatabaseConnection` (`sqlx-postgres` / `sqlx-sqlite` / `sqlx-mysql`).
- Mount `flystem_axum::auth::router` (if auth enabled), aggregated CRUD router from `flystem_axum::registry`, optional OpenAPI/Swagger router, and optional `flystem_axum::spa` static fallback.

### 4. Reference Examples
- `examples/axum-auth-demo`: Full RBAC + Bearer token authentication.
- `examples/axum-sqlite-demo`: Minimal standalone SQLite service.
- `examples/multi-crate-demo`: Aggregating multiple independent domain `rlib` crates into one Axum binary.

### 5. Verification
```bash
cargo check --workspace
cargo test --workspace
```
Confirm zero compiler errors and all unit/integration tests pass.
