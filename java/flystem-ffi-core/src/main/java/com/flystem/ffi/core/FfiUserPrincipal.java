package com.flystem.ffi.core;

/**
 * 可选的用户主体扩展接口：宿主自定义的 Spring Security {@code UserDetails} 或 Servlet {@code Principal}
 * 实现此接口后，即可零反射向 FFI 提供强类型 {@code userId}（支持 {@code String}、{@code Long}、{@code UUID} 等）
 * 与可选的 {@code tenantId}。
 *
 * <p>如果不希望业务主体类实现框架接口，也可直接向 Spring 容器注册自定义的 {@link FlystemFfiUserProvider} Bean
 * 覆盖默认实现。
 */
public interface FfiUserPrincipal {

    /**
     * 当前用户唯一标识（可返回 {@code String}、{@code Long}、{@code UUID} 等，透传时自动转为字符串）。
     */
    Object getFfiUserId();

    /**
     * 可选的租户标识（可返回 {@code String}、{@code Long}、{@code UUID} 等）。
     */
    default Object getFfiTenantId() {
        return null;
    }
}
