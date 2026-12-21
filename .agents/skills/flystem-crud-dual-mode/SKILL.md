---
name: flystem-crud-dual-mode
description: >-
  Architectural guide and router for building and integrating `flystem-crud-rs` domain modules
  that must simultaneously support BOTH mandatory deployment modes:
  (1) Standalone Rust Axum service, and
  (2) `ffi-spring-boot-starter` with centralized nativeLib bundle JAR + modular pure-Java Starter JARs
  sharing a single `flystem-native-host` (1 axum + 1 tokio runtime).
  Use this skill whenever creating a new entity/domain crate, adding service methods, or integrating
  `flystem-crud-rs` into a Rust or Java Spring Boot project.
---

# Flystem CRUD Dual-Mode Architecture Skill

Every domain module built with `flystem-crud-rs` **MUST support both deployment modes** from a single Entity-First Rust codebase.

## Mandatory Invariants (Never Violate)

1. **Business logic lives ONLY in the `service` layer**:
   - Standard CRUD (`create`, `get`, `list_page`, `update`, `delete`) and custom business operations (e.g. `batch_tx`) MUST be implemented in Rust `service` functions.
   - `axum` handlers MUST remain thin HTTP transport adapters (extract auth/params, call `service`, map response). Never put business rules or transaction orchestration directly inside Axum handlers.
2. **FFI NEVER exposes the `repo` layer**:
   - In FFI targets, `repo` stays `pub(crate) mod repo;`. Java only accesses `service` methods (via generated `*Client`) or thin Axum HTTP passthrough.
3. **FFI ALWAYS uses SeaORM `ProxyDatabase` (zero native DB drivers)**:
   - Never add `sqlx-*` features to FFI `cdylib` crates. All SQL executes via JNA upcalls to the host Java JDBC `DataSource`.
4. **Single Source of Truth for `UserId` / `TenantId` strong typing**:
   - Configure ID types **exclusively** in `Cargo.toml` features (`user-id-i64`, `user-id-string`, `tenant-id-i64`, `tenant-id-string`; default `uuid`). Never duplicate ID type config in `flystem-crud.toml`.
   - `flystem-codegen` automatically derives Java `UUID` / `Long` / `String` types for `Model` and `*Client` directly from `Cargo.toml`.
5. **Zero-reflection Java Auth**:
   - Never use reflection or custom HTTP headers (`X-User-Id`) to extract Java users. Use Spring Security (`SpringSecurityFfiUserProvider`) / Servlet (`ServletPrincipalFfiUserProvider`) with explicit `FfiUserPrincipal` interface (or a custom `FlystemFfiUserProvider` Bean).

## Routing to Mode-Specific Skills

- **Mode 1 — Standalone Rust Axum Service**: Read and follow [`../flystem-axum-standalone/SKILL.md`](../flystem-axum-standalone/SKILL.md).
- **Mode 2 — `ffi-spring-boot-starter` (Centralized `nativeLib` + Modular Pure-Java JARs)**: Read and follow [`../flystem-ffi-springboot/SKILL.md`](../flystem-ffi-springboot/SKILL.md).
- **Full Reference Specification**: [`../../../docs/deployment-modes.md`](../../../docs/deployment-modes.md).

## Shared Domain Crate Checklist (Supports Both Modes)

When creating a reusable domain crate (reference: `examples/common/catalog`):

1. Define entities in `src/entity/<name>.rs` using `#[flystem_seaorm_macros::entity(extends(BaseEntity))]` (add `TenantEntity` if multi-tenant) and `#[flystem_crud(domain = "...", display_name = "...", perm = "...")]`.
2. In `Cargo.toml`, define mutually compatible features:
   - `axum = ["dep:axum", "dep:flystem-axum"]`
   - `openapi = ["dep:utoipa", "flystem-seaorm-core/openapi", "flystem-axum?/openapi"]`
   - `ffi = ["dep:flystem-ffi", "sea-orm/proxy"]`
   - Database driver features (`postgres` / `sqlite` / `mysql`) ONLY for standalone builds.
3. In `flystem-crud.toml`, set:
   ```toml
   out_dir = "src/crud"
   targets = ["axum", "ffi"]
   openapi = true
   ffi_export_c_abi = false
   ```
4. Add 1-line `build.rs`: `fn main() { flystem_codegen_build::run(); }`.
5. Export generated CRUD in `src/lib.rs`:
   ```rust
   pub mod entity;
   pub mod crud {
       include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs"));
   }
   ```

## Final Dual-Mode Verification

Before completing any domain module change, verify BOTH modes:
1. **Mode 1**: `cargo test --workspace` (and standalone Axum example builds/passes).
2. **Mode 2**: Build `rust-modules` workspace in `--release`, update centralized `host-bundle` + modular Starters, and run `gradle -p examples/java-springboot-ffi-demo test --rerun-tasks`.
