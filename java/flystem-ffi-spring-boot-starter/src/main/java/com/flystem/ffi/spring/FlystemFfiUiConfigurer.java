package com.flystem.ffi.spring;

import org.springframework.core.io.Resource;
import org.springframework.web.servlet.config.annotation.ResourceHandlerRegistry;
import org.springframework.web.servlet.config.annotation.ViewControllerRegistry;
import org.springframework.web.servlet.config.annotation.WebMvcConfigurer;
import org.springframework.web.servlet.resource.PathResourceResolver;

import java.io.IOException;

/**
 * 同源静态前端托管与 SPA Fallback 自动配置：
 * <ul>
 *   <li>将 {@code {pathPrefix}/**} 映射到 {@code resourceLocation}（如 {@code classpath:/static/rust-ui/}）；</li>
 *   <li>命中静态文件（.js/.css/.svg 等）直接返回；</li>
 *   <li>未命中的前端路由（如 {@code /rust-ui/book}、{@code /rust-ui/book/123}）自动回退到 {@code index.html}；</li>
 *   <li>与 {@code /api/**} 完全同源，天然复用宿主 Cookie / Session / JWT，零跨域配置。</li>
 * </ul>
 */
public final class FlystemFfiUiConfigurer implements WebMvcConfigurer {

    private final String pathPrefix;
    private final String resourceLocation;
    private final String indexFile;

    public FlystemFfiUiConfigurer(FlystemFfiProperties.Ui uiProps) {
        String prefix = FlystemFfiHttpForwardFilter.normalizePrefix(uiProps.getPathPrefix());
        this.pathPrefix = prefix.isEmpty() ? "/rust-ui" : prefix;
        String loc = uiProps.getResourceLocation() == null ? "classpath:/static/rust-ui/" : uiProps.getResourceLocation().trim();
        this.resourceLocation = loc.endsWith("/") ? loc : loc + "/";
        String idx = uiProps.getIndexFile() == null || uiProps.getIndexFile().isBlank() ? "index.html" : uiProps.getIndexFile().trim();
        this.indexFile = idx;
    }

    @Override
    public void addViewControllers(ViewControllerRegistry registry) {
        String forwardTarget = "forward:" + pathPrefix + "/" + indexFile;
        registry.addViewController(pathPrefix).setViewName(forwardTarget);
        registry.addViewController(pathPrefix + "/").setViewName(forwardTarget);
    }

    @Override
    public void addResourceHandlers(ResourceHandlerRegistry registry) {
        registry.addResourceHandler(pathPrefix + "/**")
                .addResourceLocations(resourceLocation)
                .resourceChain(true)
                .addResolver(new PathResourceResolver() {
                    @Override
                    protected Resource getResource(String resourcePath, Resource location) throws IOException {
                        Resource requested = location.createRelative(resourcePath);
                        if (requested.exists() && requested.isReadable()) {
                            return requested;
                        }
                        // 带文件扩展名的缺失静态资源返回 404，其余 SPA 前端路由回退至 index.html
                        String lastSegment = resourcePath.contains("/")
                                ? resourcePath.substring(resourcePath.lastIndexOf('/') + 1)
                                : resourcePath;
                        if (lastSegment.contains(".")) {
                            return null;
                        }
                        Resource index = location.createRelative(indexFile);
                        return (index.exists() && index.isReadable()) ? index : null;
                    }
                });
    }
}
