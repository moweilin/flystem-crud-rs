package com.flystem.ffi.spring;

import com.flystem.ffi.core.FlystemFfiBridge;
import com.flystem.ffi.core.FlystemFfiModule;

import java.util.ArrayList;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * 多独立 Rust FFI 模块注册表：
 * <ul>
 *   <li>自动收集容器内全部 {@link FlystemFfiModule} Bean；</li>
 *   <li>启动期校验 HTTP 路径前缀无重复冲突；</li>
 *   <li>按<strong>最长前缀匹配</strong>将 HTTP 请求精准路由至对应模块的 {@link FlystemFfiBridge}；</li>
 *   <li>支持统一遍历全部模块执行 {@code syncSchema()}。</li>
 * </ul>
 */
public final class FlystemFfiModuleRegistry {

    public record RouteMatch(String matchedPrefix, FlystemFfiModule module) {}

    private final List<FlystemFfiModule> modules;
    private final List<RouteMatch> sortedRoutes;

    public FlystemFfiModuleRegistry(List<FlystemFfiModule> modules) {
        this.modules = modules == null ? List.of() : List.copyOf(modules);
        Map<String, FlystemFfiModule> prefixOwner = new LinkedHashMap<>();
        List<RouteMatch> routes = new ArrayList<>();

        for (FlystemFfiModule m : this.modules) {
            for (String raw : m.pathPrefixes()) {
                String norm = FlystemFfiHttpForwardFilter.normalizePrefix(raw);
                if (norm.isEmpty()) {
                    continue;
                }
                FlystemFfiModule prev = prefixOwner.putIfAbsent(norm, m);
                if (prev != null && !prev.moduleName().equals(m.moduleName())) {
                    throw new IllegalStateException(
                            "Duplicate FFI HTTP path prefix `" + norm + "` claimed by both `"
                                    + prev.moduleName() + "` and `" + m.moduleName() + "`"
                    );
                }
                routes.add(new RouteMatch(norm, m));
            }
        }
        // 按前缀长度降序，保证最长前缀优先匹配
        routes.sort(Comparator.comparingInt((RouteMatch r) -> r.matchedPrefix().length()).reversed());
        this.sortedRoutes = List.copyOf(routes);
    }

    public List<FlystemFfiModule> modules() {
        return modules;
    }

    public boolean isEmpty() {
        return modules.isEmpty();
    }

    public boolean hasHttpRoutes() {
        return !sortedRoutes.isEmpty();
    }

    public RouteMatch match(String path) {
        if (path == null || sortedRoutes.isEmpty()) {
            return null;
        }
        for (RouteMatch route : sortedRoutes) {
            String p = route.matchedPrefix();
            if (path.equals(p) || path.startsWith(p + "/")) {
                return route;
            }
        }
        return null;
    }

    public void syncAllSchemas() {
        for (FlystemFfiModule m : modules) {
            m.bridge().syncSchema();
        }
    }

    public FlystemFfiBridge firstBridgeOrNull() {
        return modules.isEmpty() ? null : modules.get(0).bridge();
    }
}
