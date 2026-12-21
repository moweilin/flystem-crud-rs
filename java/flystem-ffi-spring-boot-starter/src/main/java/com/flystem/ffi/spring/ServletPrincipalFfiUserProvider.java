package com.flystem.ffi.spring;

import com.flystem.ffi.core.FfiAuthContext;
import com.flystem.ffi.core.FfiUserPrincipal;
import com.flystem.ffi.core.FlystemFfiUserProvider;
import jakarta.servlet.http.HttpServletRequest;
import org.springframework.web.context.request.RequestAttributes;
import org.springframework.web.context.request.RequestContextHolder;
import org.springframework.web.context.request.ServletRequestAttributes;

import java.security.Principal;
import java.util.List;

/**
 * 未引入 Spring Security 时的默认 {@link FlystemFfiUserProvider}（零反射）：
 * 基于 Spring Web / Servlet 标准 {@link HttpServletRequest#getUserPrincipal()} 与 {@link HttpServletRequest#isUserInRole(String)}
 * 获取已认证主体；若自定义 {@link Principal} 实现 {@link FfiUserPrincipal}，直接读取 {@code userId}/{@code tenantId}，
 * 否则回退为 {@code principal.getName()}。
 */
public final class ServletPrincipalFfiUserProvider implements FlystemFfiUserProvider {

    private final boolean authRequired;

    public ServletPrincipalFfiUserProvider(boolean authRequired) {
        this.authRequired = authRequired;
    }

    @Override
    public FfiAuthContext currentUser() {
        RequestAttributes attrs = RequestContextHolder.getRequestAttributes();
        if (!(attrs instanceof ServletRequestAttributes servletAttrs)) {
            return new FfiAuthContext(authRequired, null, null, null, false, List.of(), List.of());
        }
        HttpServletRequest req = servletAttrs.getRequest();
        Principal principal = req.getUserPrincipal();
        if (principal == null || principal.getName() == null || principal.getName().isBlank()) {
            return new FfiAuthContext(authRequired, null, null, null, false, List.of(), List.of());
        }

        String username = principal.getName().trim();
        Object userId = username;
        Object tenantId = null;
        if (principal instanceof FfiUserPrincipal ffiPrincipal) {
            Object customUserId = ffiPrincipal.getFfiUserId();
            if (customUserId != null) {
                userId = customUserId;
            }
            tenantId = ffiPrincipal.getFfiTenantId();
        }
        boolean isAdmin = req.isUserInRole("ADMIN") || req.isUserInRole("admin");
        List<String> roles = isAdmin ? List.of("admin") : List.of();
        return FfiAuthContext.ofUser(authRequired, userId, username, tenantId, isAdmin, roles, List.of());
    }
}
