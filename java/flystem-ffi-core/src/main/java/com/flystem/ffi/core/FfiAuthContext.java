package com.flystem.ffi.core;

import com.fasterxml.jackson.annotation.JsonInclude;
import com.fasterxml.jackson.annotation.JsonProperty;

import java.util.List;
import java.util.UUID;

/**
 * 随 {@code FfiRequest} / {@code HttpFfiRequest} 单次 Downcall 透传给 Rust 的当前用户与权限上下文。
 *
 * <p>{@code userId} 与 {@code tenantId} 统一采用 {@link String} 表达，天然兼容 Java 侧
 * {@code UserDetails} / {@code Principal} 中常见的 {@code String}、{@code Long}、{@code UUID} 等任意主键类型：
 * <ul>
 *   <li>当 {@code userId} 是合法 UUID 字符串时，Rust 自动用于回填 {@code BaseEntity} 的 {@code created_by} / {@code updated_by}；</li>
 *   <li>当 {@code userId} 是 {@code Long}（如 {@code "10086"}）或业务工号字符串时，Rust 保留原值供权限与业务 Hooks 使用；</li>
 *   <li>{@code authRequired = true} 时由 Rust 统一按实体 {@code perm} 执行 RBAC 校验。</li>
 * </ul>
 */
@JsonInclude(JsonInclude.Include.NON_NULL)
public record FfiAuthContext(
        @JsonProperty("auth_required") boolean authRequired,
        @JsonProperty("user_id") String userId,
        @JsonProperty("username") String username,
        @JsonProperty("tenant_id") String tenantId,
        @JsonProperty("is_admin") boolean isAdmin,
        @JsonProperty("roles") List<String> roles,
        @JsonProperty("permissions") List<String> permissions
) {

    public static FfiAuthContext anonymous() {
        return new FfiAuthContext(false, null, null, null, false, List.of(), List.of());
    }

    public static FfiAuthContext unauthenticatedRequired() {
        return new FfiAuthContext(true, null, null, null, false, List.of(), List.of());
    }

    public static FfiAuthContext ofUser(
            boolean authRequired,
            Object userId,
            String username,
            Object tenantId,
            boolean isAdmin,
            List<String> roles,
            List<String> permissions
    ) {
        return new FfiAuthContext(
                authRequired,
                stringifyId(userId),
                username,
                stringifyId(tenantId),
                isAdmin,
                roles == null ? List.of() : List.copyOf(roles),
                permissions == null ? List.of() : List.copyOf(permissions)
        );
    }

    /** 若 {@code userId} 为合法 UUID 字符串则解析返回，否则返回 {@code null}。 */
    public UUID userIdAsUuid() {
        if (userId == null || userId.isBlank()) {
            return null;
        }
        try {
            return UUID.fromString(userId.trim());
        } catch (IllegalArgumentException ignored) {
            return null;
        }
    }

    private static String stringifyId(Object raw) {
        if (raw == null) {
            return null;
        }
        String s = raw.toString().trim();
        return s.isEmpty() ? null : s;
    }
}
