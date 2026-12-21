package com.flystem.ffi.core;

/**
 * 声明由 Starter JAR 内置的原生共享库逻辑名（如 {@code flystem_book_ffi}）。
 *
 * <p>配合 JNA 标准类路径布局（{@code win32-x86-64/<name>.dll}、{@code linux-x86-64/lib<name>.so}），
 * 宿主 Spring Boot 应用引入 Starter 后无需配置 {@code flystem.ffi.library-path} 即可自动加载。
 */
public record BundledNativeLibrary(String libraryName) {
}
