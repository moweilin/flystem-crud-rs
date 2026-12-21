package com.flystem.ffi.spring;

import com.flystem.ffi.core.FlystemFfiBridge;
import com.flystem.ffi.core.HttpFfiResponse;
import jakarta.servlet.FilterChain;
import jakarta.servlet.ServletException;
import jakarta.servlet.http.HttpServletRequest;
import jakarta.servlet.http.HttpServletResponse;
import org.springframework.web.filter.OncePerRequestFilter;

import java.io.IOException;
import java.util.ArrayList;
import java.util.Enumeration;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/**
 * 无 Client 进程内 Axum Router-over-FFI 直通转发过滤器：
 * <ul>
 *   <li>仅拦截命中 {@code flystem.ffi.http.path-prefixes} 白名单的请求，其余请求直接放行给 Java Controller；</li>
 *   <li>不自动开启 Spring 事务，事务边界完全由 Rust SeaORM（{@code db.transaction(...)} / {@code db.begin()}）自行管理；</li>
 *   <li>当前用户上下文由 {@link FlystemFfiBridge} 自动经 {@code FlystemFfiUserProvider} 提取并注入 Axum {@code Extension<FfiAuthContext>}。</li>
 * </ul>
 */
public final class FlystemFfiHttpForwardFilter extends OncePerRequestFilter {

    private static final Set<String> HOP_BY_HOP_HEADERS = Set.of(
            "connection",
            "keep-alive",
            "proxy-authenticate",
            "proxy-authorization",
            "te",
            "trailers",
            "transfer-encoding",
            "upgrade",
            "host",
            "content-length"
    );

    private final FlystemFfiModuleRegistry moduleRegistry;
    private final FlystemFfiBridge fallbackBridge;
    private final List<String> normalizedPrefixes;
    private final boolean stripPrefix;

    public FlystemFfiHttpForwardFilter(FlystemFfiBridge bridge, FlystemFfiProperties.Http httpProps) {
        this(null, bridge, httpProps);
    }

    public FlystemFfiHttpForwardFilter(
            FlystemFfiModuleRegistry moduleRegistry,
            FlystemFfiBridge fallbackBridge,
            FlystemFfiProperties.Http httpProps
    ) {
        this.moduleRegistry = moduleRegistry;
        this.fallbackBridge = fallbackBridge;
        this.stripPrefix = httpProps.isStripPrefix();
        List<String> prefixes = new ArrayList<>();
        if (httpProps.getPathPrefixes() != null) {
            for (String raw : httpProps.getPathPrefixes()) {
                String norm = normalizePrefix(raw);
                if (!norm.isEmpty()) {
                    prefixes.add(norm);
                }
            }
        }
        this.normalizedPrefixes = List.copyOf(prefixes);
    }

    @Override
    protected void doFilterInternal(
            HttpServletRequest request,
            HttpServletResponse response,
            FilterChain filterChain
    ) throws ServletException, IOException {
        String uri = request.getRequestURI();
        FlystemFfiBridge targetBridge = null;
        String matchedPrefix = null;

        if (moduleRegistry != null && moduleRegistry.hasHttpRoutes()) {
            FlystemFfiModuleRegistry.RouteMatch match = moduleRegistry.match(uri);
            if (match != null) {
                matchedPrefix = match.matchedPrefix();
                targetBridge = match.module().bridge();
            }
        }
        if (targetBridge == null && fallbackBridge != null) {
            matchedPrefix = findMatchedPrefix(uri);
            if (matchedPrefix != null) {
                targetBridge = fallbackBridge;
            }
        }
        if (targetBridge == null) {
            filterChain.doFilter(request, response);
            return;
        }

        String forwardPath = uri;
        if (stripPrefix) {
            forwardPath = uri.substring(matchedPrefix.length());
            if (forwardPath.isEmpty()) {
                forwardPath = "/";
            }
        }
        String query = request.getQueryString();
        String fullUri = (query == null || query.isEmpty()) ? forwardPath : (forwardPath + "?" + query);

        List<List<String>> headers = collectHeaders(request);
        byte[] body = request.getInputStream().readAllBytes();

        HttpFfiResponse ffiResp = targetBridge.httpCall(request.getMethod(), fullUri, headers, body);

        response.setStatus(ffiResp.status());
        if (ffiResp.headers() != null) {
            for (List<String> pair : ffiResp.headers()) {
                if (pair.size() >= 2) {
                    String name = pair.get(0);
                    String val = pair.get(1);
                    if (name != null && !HOP_BY_HOP_HEADERS.contains(name.toLowerCase(Locale.ROOT))) {
                        response.addHeader(name, val);
                    }
                }
            }
        }
        byte[] respBody = ffiResp.body();
        if (respBody != null && respBody.length > 0) {
            response.setContentLength(respBody.length);
            response.getOutputStream().write(respBody);
        }
    }

    private String findMatchedPrefix(String uri) {
        if (uri == null || normalizedPrefixes.isEmpty()) {
            return null;
        }
        for (String prefix : normalizedPrefixes) {
            if (uri.equals(prefix) || uri.startsWith(prefix + "/")) {
                return prefix;
            }
        }
        return null;
    }

    private static List<List<String>> collectHeaders(HttpServletRequest req) {
        List<List<String>> out = new ArrayList<>();
        Enumeration<String> names = req.getHeaderNames();
        if (names == null) {
            return out;
        }
        while (names.hasMoreElements()) {
            String name = names.nextElement();
            if (HOP_BY_HOP_HEADERS.contains(name.toLowerCase(Locale.ROOT))) {
                continue;
            }
            Enumeration<String> vals = req.getHeaders(name);
            while (vals != null && vals.hasMoreElements()) {
                out.add(List.of(name, vals.nextElement()));
            }
        }
        return out;
    }

    static String normalizePrefix(String raw) {
        if (raw == null) {
            return "";
        }
        String trimmed = raw.trim();
        if (trimmed.isEmpty() || "/".equals(trimmed)) {
            return "";
        }
        String withLeading = trimmed.startsWith("/") ? trimmed : "/" + trimmed;
        return withLeading.endsWith("/") ? withLeading.substring(0, withLeading.length() - 1) : withLeading;
    }
}
