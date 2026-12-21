# Java 21 + Spring Boot 3.4 + JPA + 内嵌 Rust FFI 示例

本示例完整演示 `flystem-crud-rs` 的 **Rust 共享领域库 + Java 公共 FFI Starter + 双通道运行时** 架构：

1. **零重复实体 / CRUD**：`rust-ffi/` 不再维护任何重复实体或 CRUD 代码，直接以 `default-features = false, features = ["ffi"]` 依赖共享领域库 [`examples/common/catalog`](../common/catalog)（表 `demo_books`），仅编译纯 SeaORM `ProxyDatabase`（零原生 DB 驱动、零 Axum/OpenAPI）。
2. **专用 Java 公共库（[`../../java`](../../java)）**：
   - `flystem-ffi-core`（纯 Java 21 + JNA + JDBC）：提供 `FlystemFfiBridge`、`FfiAuthContext`、`FlystemFfiUserProvider`、`SharedThreadBudget`（200 ↔ 190 ↔ 192 动态配额同步）；
   - `flystem-ffi-spring-boot-starter`：自动装配 Spring `DataSourceUtils` 事务复用、`FlystemRuntimeManager`（托管 Rust Tokio 启停）、以及 `/api/book/**` 动态精确路由直通转发器。
3. **Java 用户上下文透传与 Rust 统一鉴权**：每次 FFI 调用自动由 `FlystemFfiUserProvider` 提取当前用户并装入 `FfiRequest.auth`，由 Rust `ffi::dispatch` 统一执行 `demo:book:read` / `demo:book:write` 权限校验与 `created_by` / `updated_by` 审计回填。
4. **Java 客户端代码生成**：`BookNativeClient.java` 由 `flystem-codegen` 生成，无需手写。

## 快速运行

### 1. 构建 `flystem-codegen` 并重新生成（可选，生成结果已提交）
```powershell
cargo build --manifest-path ..\..\Cargo.toml -p flystem-codegen
..\..\target\debug\flystem-codegen.exe rust-generate `
  --manifest-path ..\common\catalog `
  --java-out-dir src\main\java\com\flystem\demo\ffi `
  --java-mode core `
  --java-package com.flystem.demo.ffi
```

### 2. 构建内嵌 Rust `cdylib`
```powershell
cargo build --manifest-path rust-ffi\Cargo.toml
```

### 3. 运行集成测试 / 启动 Spring Boot
```powershell
gradle test
gradle bootRun
```

启动后可访问：
- `POST /api/book`、`GET /api/book`、`POST /api/book/page`、`GET /api/book/_meta`、`GET/PUT/DELETE /api/book/{id}`（由 Starter 自动直通转发至 Rust）
- `GET /api/runtime/budget`（查看 Java + Rust 共享线程配额快照）
- `POST /api/hybrid/books`（演示 Rust FFI + Spring Data JPA 同 `@Transactional` 协同写入）
