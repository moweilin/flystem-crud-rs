package com.flystem.ffi.core;

import java.util.List;
import java.util.Objects;

/**
 * 单个独立 Rust FFI Native 模块的注册描述（可同时在 Spring 容器中注册多个）。
 *
 * @param moduleName   模块逻辑名（如 {@code "catalog"}、{@code "note"}）
 * @param libraryName  原生共享库逻辑名（如 {@code "flystem_catalog_ffi"}）
 * @param bridge       本模块专属 {@link FlystemFfiBridge}
 * @param pathPrefixes 本模块声明承接的 HTTP 路径前缀列表（如 {@code ["/api/book", "/api/rust"]}，为空表示纯 Client 模块）
 */
public record FlystemFfiModule(
        String moduleName,
        String libraryName,
        FlystemFfiBridge bridge,
        List<String> pathPrefixes
) {
    public FlystemFfiModule {
        Objects.requireNonNull(moduleName, "moduleName must not be null");
        Objects.requireNonNull(libraryName, "libraryName must not be null");
        Objects.requireNonNull(bridge, "bridge must not be null");
        pathPrefixes = pathPrefixes == null ? List.of() : List.copyOf(pathPrefixes);
    }
}
