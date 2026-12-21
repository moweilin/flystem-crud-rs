# 核心交付模式规范（必须同时支持的两种模式）

`flystem-crud-rs` 的核心架构约束是：**同一套 Rust 领域模块（Entity + Repo + Service）必须同时支持以下两种交付模式**，且严格遵守分层规范：

- **业务唯一来源在 `service` 层**：标准 CRUD 与自定义业务逻辑（如 `batch_tx`）全部下沉至 Rust `service` 层；
- **`axum` 仅作薄 HTTP 传输适配**：不写业务逻辑，直接委托给 `service` 层；
- **FFI 永不暴露 `repo` 层**：Java 端只能通过 `service` 层方法（生成的强类型 `*Client`）或 HTTP 直通路由访问 Rust。

---

## 模式 1：独立 Axum 服务（Standalone Rust Axum Service）

适用于独立部署的 Rust 微服务、单体后端或云原生容器服务。

### 架构链路

```text
HTTP Client / Frontend
   │
   ▼
Axum 0.8 Router (flystem-axum + 自动汇聚的 CRUD Handler + 自定义薄 Handler)
   │  ├── CrudAuth (Bearer Token + RBAC 权限校验 + actor_id 提取)
   │  ├── OpenAPI / Swagger UI (utoipa)
   │  └── SPA 静态页面托管 (spa fallback)
   ▼
Rust service 层 (标准 CRUD + 自定义业务 Service)
   ▼
SeaORM 2 + 原生 sqlx 驱动 (PostgreSQL / SQLite / MySQL)
```

### 关键配置与特性

1. **领域 crate 配置（`Cargo.toml`）**：
   - 同时保留 `axum`（独立服务）与 `ffi`（内嵌 Java）两个 feature，避免重复定义实体：
   ```toml
   [features]
   default = ["axum", "openapi", "sqlite"]
   axum = ["dep:axum", "dep:flystem-axum"]
   openapi = ["dep:utoipa", "flystem-seaorm-core/openapi", "flystem-axum?/openapi"]
   sqlite = ["sea-orm/sqlx-sqlite", "sea-orm/runtime-tokio-rustls", "sea-orm/schema-sync"]
   ffi = ["dep:flystem-ffi", "sea-orm/proxy"]
   ```
2. **代码生成配置（`flystem-crud.toml`）**：
   ```toml
   out_dir = "src/crud"
   targets = ["axum", "ffi"]   # 同时生成 Axum Handler 与 FFI Dispatch（均带 #[cfg(feature = "...")] 隔离）
   openapi = true
   ffi_export_c_abi = false    # 领域 rlib 不导出顶层 C ABI，由聚合/插件 cdylib 导出
   ```
3. **零样板接入**：
   - `build.rs` 仅需一行 `flystem_codegen_build::run();`；
   - `lib.rs` 中 `pub mod crud { include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs")); }`；
   - 启动服务时由 `flystem_axum::registry` 自动汇聚全部实体路由、聚合 `/_meta` 与 OpenAPI 文档。
4. **参考示例**：
   - `examples/axum-auth-demo`（带完整 RBAC 与 JWT/Session 认证）
   - `examples/axum-sqlite-demo`（最简独立 SQLite 服务）
   - `examples/multi-crate-demo`（多领域 crate 聚合为单一独立 Axum 服务）

---

## 模式 2：`ffi-spring-boot-starter`（集中 `nativeLib` + 分模块 JAR）

适用于将多个独立的 Rust 领域模块直接内嵌到现有 Java 21 / Spring Boot 3 应用进程中运行（零独立端口、零网络序列化开销、复用宿主 JDBC 连接池与事务），同时**全进程不重复 `axum` 与 `tokio` 运行时**。

### 核心架构图

```text
                    Java 21 / Spring Boot 3 进程
 ┌─────────────────────────────────────────────────────────────────┐
 │ Web 请求 ──► 唯一 FlystemFfiHttpForwardFilter                   │
 │                 │ (按最长路径前缀路由)                            │
 │                 ▼                                               │
 │        FlystemFfiModuleRegistry (自动聚合全部插件模块)           │
 │           ├──► catalog-ffi-spring-boot-starter (纯 Java JAR)    │
 │           │      └── BookClient (CRUD + batchTx)                │
 │           └──► note-ffi-spring-boot-starter    (纯 Java JAR)    │
 │                  └── ReadingNoteClient (CRUD)                   │
 │                                                                 │
 │ Java @Service (@Transactional / TransactionTemplate / 手动事务) │
 │    └──► 直接注入 BookClient / ReadingNoteClient                 │
 │                                                                 │
 │ FlystemFfiHostManager (解压至同一进程目录 + ABI_FINGERPRINT强校验)│
 └──────────────────────────────┬──────────────────────────────────┘
                                │ JNA (同线程 Downcall + JDBC Upcall)
 ┌──────────────────────────────▼──────────────────────────────────┐
 │ 集中式 Native Bundle JAR (flystem-native-host-bundle)           │
 │   META-INF/native/<win32-x86-64 | linux-x86-64>/                │
 │     ├── host-manifest.txt                                       │
 │     ├── std-<hash>.dll / libstd-<hash>.so                       │
 │     ├── flystem_native_host.dll/.so  ◄── 唯一 1 份 axum + tokio │
 │     ├── flystem_catalog_ffi.dll/.so  (动态链接 host，~1.6 MB)   │
 │     └── flystem_note_ffi.dll/.so     (动态链接 host，~1.4 MB)   │
 └─────────────────────────────────────────────────────────────────┘
```

### 1. 集中 `nativeLib` + 分模块 JAR 的打包规范

本模式将**原生二进制**与**各业务模块的 Java 客户端 API**解耦，保证多模块并存且零重复运行时：

1. **全局唯一原生库 JAR（`flystem-native-host-bundle`）**：
   - 统一存放共享宿主 `flystem_native_host.dll/.so`、同版本 `std-<hash>.dll/.so`、`host-manifest.txt`，以及全部业务插件 `.dll/.so`（位于 `META-INF/native/<jna-platform>/`）；
   - 所有插件在同一个 Rust Workspace 下以同一 `rust-toolchain.toml` 与 `Cargo.lock` 统一编译发布，杜绝跨模块依赖漂移；
   - 启动期 `FlystemFfiHostManager` 自动将全部原生库解压到同一进程私有临时目录（Windows 自动调用 `SetDllDirectoryW`），**无需任何 `PATH`、`LD_LIBRARY_PATH` 或 `flystem.ffi.library-path` 配置**。
2. **各业务子模块独立纯 Java Starter JAR**：
   - 每个 Rust 业务插件（如 `catalog-ffi`、`note-ffi`）的 `flystem-crud.toml` 配置：
     ```toml
     out_dir = "src/crud"
     targets = ["ffi"]
     openapi = false
     ffi_export_c_abi = false
     java_starter = true
     java_native_external = true                       # 本子模块 JAR 仅含纯 Java，原生库由集中 Bundle JAR 提供
     java_http_prefixes = ["/api/book", "/api/rust"]   # 声明本模块承接的 HTTP 路径前缀
     ```
   - 仅在 `cargo build --release` 时自动同步更新 Starter（兼容 Maven `pom.xml` + Gradle `build.gradle.kts`，无任何 `cargo build` 回调任务）；
   - 自动生成带唯一类名与 `@Qualifier` 隔离的 `<Module>AutoConfiguration`，注册专属 `FlystemFfiBridge`、`FlystemFfiModule` 及强类型 `*Client` Bean，多 Starter 并存零 Bean 冲突。
   - *注：若需单模块独立分发，也可将 `java_native_external` 保持默认 `false`，让各子模块 JAR 各自携带同版本编译的插件库（仅宿主单独打包），Java 运行时代码零差异。*

### 2. 双通道、事务与分层规则

| 调用通道 | 入口 | 事务规则 | 适用场景 |
| :--- | :--- | :--- | :--- |
| **通道 1：Web HTTP 直通** | `FlystemFfiHttpForwardFilter` → `flystem_http_call` → 插件 `axum::Router` → Rust `service` | **不自动包 Spring 事务**，由 SeaORM 自主控制 `db.begin()` / `commit()` / `rollback()` | 前端/外部调用 `/api/book/**`、`/api/reading_note/**` 及自定义 Rust HTTP 接口 |
| **通道 2：Java 内部 Service Client** | `@Autowired BookClient` → `flystem_crud_call` → 直达 Rust `service`（含 `#[flystem_ffi]` 自定义方法） | 无外层事务时由 SeaORM 自主管理；**有外层 Spring `@Transactional`、`TransactionTemplate` 或自定义 `ConnectionProvider` 手动事务时自动共享 JDBC 连接**，Rust 内部子事务自动降级为 JDBC `Savepoint`（`PROPAGATION_NESTED`） | Java 业务 `@Service` 内部调用 Rust 领域逻辑或与 Java JPA 跨表原子事务 |

### 3. 强类型配置、安全与运行时保障

- **ABI 一致性防线（Fail-Fast）**：
  - 仓库根 `rust-toolchain.toml` 锁定 `rustc` 精确版本，工作区共享唯一 `Cargo.lock`；
  - `flystem-native-host` 在编译期生成 `ABI_FINGERPRINT`（含 `rustc` 版本、commit、`target`、`user-id-*`/`tenant-id-*`），各插件通过 `flystem_native_host::export_module_abi!()` 导出；
  - Java 启动加载插件时逐字节校验，不一致立即抛出 `NativeAbiMismatchException`。
- **强类型 `UserId` / `TenantId`（唯一配置源：`Cargo.toml` features）**：
  - 默认 `Uuid`；按需在 `Cargo.toml` 中启用 `user-id-i64` / `user-id-string`、`tenant-id-i64` / `tenant-id-string`；
  - Rust 实体审计列、`FfiAuthContext` 与生成的 Java `*Client`（`Model.createdBy/updatedBy/tenantId`、`actorId`）全链路强类型自动对齐。
- **零反射用户上下文**：
  - 自动适配 Spring Security（`SpringSecurityFfiUserProvider`）与纯 Servlet（`ServletPrincipalFfiUserProvider`），自定义 `UserDetails`/`Principal` 实现 `FfiUserPrincipal` 接口即可零反射传递强类型 `userId`/`tenantId`。
- **全局唯一 Tokio Runtime 与线程配额**：
  - 仅对 `flystem_native_host` 初始化 1 次 Tokio Runtime，通过 `SharedThreadBudget` 实时与 Java 线程池共享总线程上限（如 200 ↔ 190 ↔ 192）。
- **前端页面内嵌**：
  - 通过 `flystem.ffi.ui.enabled = true`（`FlystemFfiUiConfigurer`）将 Rust/Svelte 前端静态产物同源托管至 `/rust-ui`（带 SPA Fallback），零跨域。

### 4. Java 业务应用接入示例

`build.gradle.kts`：
```kotlin
dependencies {
    implementation("org.springframework.boot:spring-boot-starter-web")
    implementation("org.springframework.boot:spring-boot-starter-data-jpa")

    // 1. 集中式原生库包（唯一 1 份 host + std + 全部插件 .dll/.so）
    runtimeOnly("com.flystem.ffi:flystem-native-host-bundle:0.1.0")
    // 2. 按需引入独立纯 Java 子模块 Starter
    implementation("com.flystem.ffi:catalog-ffi-spring-boot-starter:0.1.0")
    implementation("com.flystem.ffi:note-ffi-spring-boot-starter:0.1.0")
}
```

`application.yml`：
```yaml
flystem:
  ffi:
    backend: mysql
    auth:
      required: false
    http:
      enabled: true           # 开启多模块 Axum HTTP 直通（前缀由各 Starter 自动声明）
    schema:
      auto-sync: true         # 启动期自动遍历全部注册模块执行 Entity-First 幂等建表
    ui:
      enabled: true
      path-prefix: /rust-ui
    runtime:
      enabled: true           # 全局仅初始化 1 次宿主 Tokio Runtime
      worker-threads: 4
      max-blocking-threads: 32
```

---

## 两种模式速查对比

| 维度 | 模式 1：独立 Axum 服务 | 模式 2：`ffi-spring-boot-starter`（集中 `nativeLib` + 分模块 JAR） |
| :--- | :--- | :--- |
| **部署形态** | 独立 Rust 二进制进程 / 容器 | 内嵌于 Java Spring Boot 进程（1 个原生包 + N 个纯 Java 模块 Starter） |
| **数据库访问** | SeaORM + 原生 `sqlx` 连接池 | SeaORM `ProxyDatabase`（零原生驱动，强制回调 Java JDBC 连接池） |
| **事务管理** | Rust SeaORM 自主管理 | HTTP 直通由 SeaORM 自主管理；Java 调 `*Client` 自动参与 `@Transactional` / `TransactionTemplate` + `Savepoint` 嵌套 |
| **Axum / Tokio 实例数** | 进程内 1 份 | 进程内共享 `flystem_native_host` **唯一 1 份**（零重复） |
| **认证来源** | `flystem-auth`（Bearer Token） | Java Spring Security / Servlet `Principal` / `FfiUserPrincipal` 透传 |
| **参考示例** | `examples/axum-auth-demo`、`examples/multi-crate-demo` | `examples/java-springboot-ffi-demo` |

---

## 研发交付检查清单（必检）

新增或修改任何共享领域模块时，务必同时验证以下两项：
1. **模式 1 验证**：`cargo test --workspace` 及独立 Axum 示例可正常构建运行；
2. **模式 2 验证**：在统一 `rust-toolchain.toml` + `Cargo.lock` 下构建 `flystem-native-host` 与各插件 `--release`，同步更新集中原生包与子模块 Starter，运行 `gradle -p examples/java-springboot-ffi-demo test --rerun-tasks` 确保双插件共享单宿主、ABI 校验、Axum 路由、强类型 Client 与跨表事务全部通过。
