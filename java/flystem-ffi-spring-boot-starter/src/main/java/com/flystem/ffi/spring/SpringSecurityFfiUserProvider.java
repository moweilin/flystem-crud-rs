package com.flystem.ffi.spring;

import com.flystem.ffi.core.FfiAuthContext;
import com.flystem.ffi.core.FfiUserPrincipal;
import com.flystem.ffi.core.FlystemFfiUserProvider;
import org.springframework.security.authentication.AnonymousAuthenticationToken;
import org.springframework.security.core.Authentication;
import org.springframework.security.core.GrantedAuthority;
import org.springframework.security.core.context.SecurityContextHolder;

import java.util.ArrayList;
import java.util.List;

/**
 * 基于 Spring Security {@link SecurityContextHolder} 的默认 {@link FlystemFfiUserProvider}（零反射）：
 * <ul>
 *   <li>若 {@code Authentication.getPrincipal()} 实现了 {@link FfiUserPrincipal}，直接读取 {@link FfiUserPrincipal#getFfiUserId()}
 *       与 {@link FfiUserPrincipal#getFfiTenantId()}（兼容 {@code String}、{@code Long}、{@code UUID} 等任意用户 ID 类型）；</li>
 *   <li>否则直接使用 {@code Authentication.getName()} 作为 {@code userId} 与 {@code username}；</li>
 *   <li>角色（{@code ROLE_*}）与权限码直接来自 {@code Authentication.getAuthorities()}；</li>
 *   <li>若需对接无法实现 {@link FfiUserPrincipal} 的第三方主体，可注册自定义 {@link FlystemFfiUserProvider} Bean 覆盖本实现。</li>
 * </ul>
 */
public final class SpringSecurityFfiUserProvider implements FlystemFfiUserProvider {

    private final boolean authRequired;

    public SpringSecurityFfiUserProvider(boolean authRequired) {
        this.authRequired = authRequired;
    }

    @Override
    public FfiAuthContext currentUser() {
        Authentication auth = SecurityContextHolder.getContext().getAuthentication();
        if (auth == null || !auth.isAuthenticated() || auth instanceof AnonymousAuthenticationToken) {
            return new FfiAuthContext(authRequired, null, null, null, false, List.of(), List.of());
        }

        String username = auth.getName();
        Object userId = username;
        Object tenantId = null;
        Object principal = auth.getPrincipal();
        if (principal instanceof FfiUserPrincipal ffiPrincipal) {
            Object customUserId = ffiPrincipal.getFfiUserId();
            if (customUserId != null) {
                userId = customUserId;
            }
            tenantId = ffiPrincipal.getFfiTenantId();
        }

        List<String> roles = new ArrayList<>();
        List<String> permissions = new ArrayList<>();
        boolean isAdmin = false;

        if (auth.getAuthorities() != null) {
            for (GrantedAuthority ga : auth.getAuthorities()) {
                String authority = ga.getAuthority();
                if (authority == null || authority.isBlank()) {
                    continue;
                }
                if (authority.startsWith("ROLE_")) {
                    String role = authority.substring("ROLE_".length());
                    roles.add(role);
                    if ("admin".equalsIgnoreCase(role)) {
                        isAdmin = true;
                    }
                } else {
                    permissions.add(authority);
                    if ("*".equals(authority)) {
                        isAdmin = true;
                    }
                }
            }
        }

        return FfiAuthContext.ofUser(authRequired, userId, username, tenantId, isAdmin, roles, permissions);
    }
}
