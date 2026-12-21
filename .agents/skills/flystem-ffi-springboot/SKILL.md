---
name: flystem-ffi-springboot
description: >-
  Step-by-step runbook for Mode 2: integrating multiple independent Rust FFI plugin modules into
  a Java 21 / Spring Boot 3 application via `ffi-spring-boot-starter` using centralized `nativeLib`
  JAR (`flystem-native-host-bundle`) + modular pure-Java Starter JARs, sharing a single
  `flystem-native-host` dylib (1 axum + 1 tokio runtime) with strict ABI_FINGERPRINT verification.
  Use when creating Rust FFI plugins, generating Java Starters, configuring Axum HTTP passthrough,
  custom `#[flystem_ffi]` service methods, or Java/Rust hybrid transactions.
---

# Mode 2: `ffi-spring-boot-starter` (Centralized `nativeLib` + Modular JARs)

Use this workflow to embed one or more independent Rust FFI modules into Java 21 / Spring Boot 3 with **1 shared `axum` + 1 shared `tokio` runtime** and **zero duplicate runtimes**.

## Core Rules

1. **Unified Toolchain & Lockfile**:
   - Keep `flystem-native-host` and all plugin crates (`*-ffi`) pinned to the exact same `rust-toolchain.toml` and shared Workspace `Cargo.lock`.
   - Every plugin crate MUST call `flystem_native_host::export_module_abi!();` in `src/lib.rs` so `FlystemFfiHostManager` performs fail-fast `ABI_FINGERPRINT` verification at Java startup.
2. **Centralized `nativeLib` + Modular Pure-Java JARs**:
   - **1 Global Native Bundle JAR** (`flystem-native-host-bundle`): holds `META-INF/native/<jna-platform>/` containing `host-manifest.txt`, `std-<hash>.dll`/`.so`, `flystem_native_host.dll`/`.so`, and all compiled plugin `.dll`/`.so` files.
   - **N Independent Module Starter JARs** (`<module>-ffi-spring-boot-starter`): set `java_starter = true` and `java_native_external = true` in `flystem-crud.toml` so each module Starter is a lightweight pure-Java JAR (no `.dll`/`.so`, no `cargo build` task).
   - *(Note: `java_native_external = false` is also supported if a team prefers each plugin Starter JAR to embed its own plugin `.dll`/`.so` alongside the separate host JAR; Java runtime code is identical.)*
3. **Dual-Channel Runtime & Transactions**:
   - **Channel 1 (Web HTTP Passthrough)**: `FlystemFfiHttpForwardFilter` + `FlystemFfiModuleRegistry` routes requests by longest `java_http_prefixes` match to the owning plugin's `flystem_http_call` (in-process `axum::Router` → Rust `service`). Never wrap HTTP passthrough in Spring `@Transactional`; SeaORM manages its own transactions.
   - **Channel 2 (Java Internal Service Client)**: Java `@Service` injects generated `*Client` beans (calling `flystem_crud_call` → Rust `service`). Without outer Spring tx, SeaORM manages tx; inside Spring `@Transactional`, `TransactionTemplate`, or a custom `ConnectionProvider`, Rust shares the JDBC connection and downgrades nested SeaORM `begin/commit/rollback` to JDBC `Savepoint` (`PROPAGATION_NESTED`).
4. **Custom Service Methods (`#[flystem_ffi]`)**:
   - Annotate custom Rust `service` functions with `#[flystem_seaorm_macros::flystem_ffi(entity = "book", perm = "demo:book:write")]`:
     ```rust
     #[flystem_seaorm_macros::flystem_ffi(entity = "book", perm = "demo:book:write")]
     pub async fn batch_tx(
         db: &DatabaseConnection,
         req: BatchTxRequest,
         actor_id: Option<UserId>,
     ) -> Result<BatchTxResult, CrudError>
     ```
   - `flystem-codegen` automatically generates the Rust `crud/ffi.rs` dispatch arm AND strongly-typed Java `record` DTOs + method (`bookClient.batchTx(...)`).
   - Axum handlers MUST call that exact same `service` function (no business logic in Axum).

## Step-by-Step Procedure

### 1. Create Plugin Crate in Shared Rust Workspace
- Add the new plugin crate to `rust-modules/Cargo.toml` workspace members.
- In plugin `Cargo.toml`:
  - `crate-type = ["cdylib"]`
  - Depend on `flystem-native-host` (shared `dylib`), `flystem-ffi` (`features = ["http"]`), `flystem-seaorm-core` (`features = ["crud"]`), `flystem-seaorm-macros`, and any shared domain `rlib` with `default-features = false, features = ["ffi"]`.
  - If using non-UUID user/tenant IDs, enable `user-id-i64` / `user-id-string` / `tenant-id-i64` / `tenant-id-string` consistently on `flystem-native-host` & `flystem-ffi`.
  - Add `[build-dependencies] flystem-codegen-build`.
- Add 1-line `build.rs`: `fn main() { flystem_codegen_build::run(); }`.
- Add `flystem-crud.toml`:
  ```toml
  out_dir = "src/crud"
  targets = ["ffi"]
  openapi = false
  ffi_export_c_abi = false
  java_starter = true
  java_native_external = true
  java_http_prefixes = ["/api/<module>"]
  ```
- In `src/lib.rs`:
  - Call `flystem_native_host::export_module_abi!();`.
  - Export `flystem_http_call` (thin `axum::Router` delegating to `service`), `flystem_crud_call` (dispatching `sync_schema`, `meta`, custom `#[flystem_ffi]` actions, and entity CRUD), and `flystem_crud_free` (delegating to `flystem_native_host::free_c_string`).

### 2. Build Release Native Binaries & Package Centralized `host-bundle`
1. Build workspace in `--release` (so `build.rs` regenerates each module's Java Starter):
   ```bash
   cargo build --offline --release --manifest-path rust-modules/Cargo.toml
   ```
2. Copy into `host-bundle/src/main/resources/META-INF/native/<jna-platform>/`:
   - `std-<hash>.dll` / `libstd-<hash>.so` (from `rustc --print sysroot` → `lib/rustlib/<target>/lib/`)
   - `flystem_native_host.dll` / `libflystem_native_host.so`
   - All plugin `.dll` / `.so` files (for centralized Mode 1)
   - `host-manifest.txt` listing the `std-*` filename and `flystem_native_host` filename (one per line).

### 3. Wire Java Spring Boot Host Application
- In `build.gradle.kts` / `pom.xml`:
  - `runtimeOnly` the centralized `flystem-native-host-bundle` JAR.
  - `implementation` each needed module Starter JAR (`catalog-ffi-spring-boot-starter`, `note-ffi-spring-boot-starter`, etc.).
- In `application.yml`:
  ```yaml
  flystem:
    ffi:
      backend: mysql          # postgres | mysql | sqlite
      auth:
        required: false       # set true in production to enforce RBAC in Rust
      http:
        enabled: true         # routes auto-collected from FlystemFfiModule beans
      schema:
        auto-sync: true       # runs sync_schema on all registered modules at startup
      ui:
        enabled: true         # optional same-origin /rust-ui SPA hosting
        path-prefix: /rust-ui
      runtime:
        enabled: true         # initializes 1 global Tokio runtime on flystem_native_host
  ```
- Custom Java `UserDetails` / `Principal` classes implement `com.flystem.ffi.core.FfiUserPrincipal` for zero-reflection `userId`/`tenantId` propagation.

### 4. Verification
- Run `gradle -p examples/java-springboot-ffi-demo test --rerun-tasks` and verify:
  1. `runtimeManager.isUsingSharedHost() == true` (1 single Tokio Runtime);
  2. Every plugin reports `shared_tokio_active == true`;
  3. `FlystemFfiHostManager.verifyPluginAbi` throws `NativeAbiMismatchException` on mismatch;
  4. Multi-module HTTP routes, `*Client` CRUD + `#[flystem_ffi]` custom methods, Java JPA `@Transactional` + `Savepoint` nested rollback, and `/rust-ui` SPA fallback all pass.
