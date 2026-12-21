package com.flystem.ffi.core;

/**
 * 宿主侧当前用户上下文提取 SPI（如从 Spring Security {@code SecurityContextHolder}、Sa-Token 或 {@code ThreadLocal} 读取）。
 *
 * <p>{@link FlystemFfiBridge} 在每次 FFI 调用时自动拉取并随请求信封透传给 Rust，
 * 无论通过 HTTP 直通路由还是直接调用生成的 {@code *NativeClient} 均自动受 Rust 权限校验保护。
 */
@FunctionalInterface
public interface FlystemFfiUserProvider {

    FfiAuthContext currentUser();

    static FlystemFfiUserProvider anonymous() {
        return FfiAuthContext::anonymous;
    }
}
