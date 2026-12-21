package com.flystem.ffi.spring;

import com.fasterxml.jackson.databind.ObjectMapper;
import com.flystem.ffi.core.BundledNativeLibrary;
import com.flystem.ffi.core.ConnectionProvider;
import com.flystem.ffi.core.FlystemFfiBridge;
import com.flystem.ffi.core.FlystemFfiHostManager;
import com.flystem.ffi.core.FlystemFfiModule;
import com.flystem.ffi.core.FlystemFfiUserProvider;
import com.flystem.ffi.core.SharedThreadBudget;
import org.springframework.beans.factory.ObjectProvider;
import org.springframework.beans.factory.SmartInitializingSingleton;
import org.springframework.boot.autoconfigure.AutoConfiguration;
import org.springframework.boot.autoconfigure.condition.ConditionalOnClass;
import org.springframework.boot.autoconfigure.condition.ConditionalOnMissingBean;
import org.springframework.boot.autoconfigure.condition.ConditionalOnMissingClass;
import org.springframework.boot.autoconfigure.condition.ConditionalOnProperty;
import org.springframework.boot.context.properties.EnableConfigurationProperties;
import org.springframework.context.annotation.Bean;
import org.springframework.jdbc.datasource.DataSourceUtils;
import org.springframework.web.servlet.config.annotation.WebMvcConfigurer;

import javax.sql.DataSource;
import java.nio.file.Path;
import java.sql.Connection;
import java.util.List;

/**
 * Spring Boot 自动装配：
 * <ul>
 *   <li>{@link FlystemFfiHostManager}：共享 Rust {@code dylib} 宿主加载器与 ABI 指纹强校验；</li>
 *   <li>{@link FlystemFfiModuleRegistry}：自动聚合多个独立 Rust FFI 模块（路由冲突校验 + 批量建表）；</li>
 *   <li>{@link SharedThreadBudget}：跨语言共享线程配额池（200 ↔ 190 ↔ 192）；</li>
 *   <li>{@link FlystemFfiUserProvider}：当前用户信息 SPI（默认 {@link SpringSecurityFfiUserProvider} / {@link ServletPrincipalFfiUserProvider}，业务侧可自定义覆盖）；</li>
 *   <li>{@link FlystemRuntimeManager}：全局唯一托管 Rust Tokio Runtime 启停；</li>
 *   <li>{@link FlystemFfiHttpForwardFilter}：按最长路径前缀将 HTTP 请求直通转发至对应 Rust 模块 Axum Router；</li>
 *   <li>{@link FlystemFfiUiConfigurer}：同源静态页面托管与 SPA Fallback。</li>
 * </ul>
 */
@AutoConfiguration
@EnableConfigurationProperties(FlystemFfiProperties.class)
public class FlystemFfiAutoConfiguration {

    @Bean
    @ConditionalOnMissingBean
    public FlystemFfiHostManager flystemFfiHostManager() {
        FlystemFfiHostManager mgr = new FlystemFfiHostManager();
        mgr.ensureHostLoaded();
        return mgr;
    }

    @Bean(destroyMethod = "close")
    @ConditionalOnMissingBean
    public SharedThreadBudget sharedThreadBudget(FlystemFfiProperties props) {
        FlystemFfiProperties.Budget b = props.getBudget();
        return new SharedThreadBudget(b.getTotal(), b.getJavaCore(), b.getMinJava(), b.getQueueCapacity());
    }

    @Bean
    @ConditionalOnMissingBean(FlystemFfiUserProvider.class)
    @ConditionalOnClass(name = "org.springframework.security.core.context.SecurityContextHolder")
    public FlystemFfiUserProvider springSecurityFfiUserProvider(FlystemFfiProperties props) {
        return new SpringSecurityFfiUserProvider(props.getAuth().isRequired());
    }

    @Bean
    @ConditionalOnMissingBean(FlystemFfiUserProvider.class)
    @ConditionalOnMissingClass("org.springframework.security.core.context.SecurityContextHolder")
    public FlystemFfiUserProvider servletPrincipalFfiUserProvider(FlystemFfiProperties props) {
        return new ServletPrincipalFfiUserProvider(props.getAuth().isRequired());
    }

    @Bean
    @ConditionalOnMissingBean
    public ConnectionProvider flystemConnectionProvider(DataSource dataSource) {
        return new ConnectionProvider() {
            @Override
            public Connection acquire() {
                return DataSourceUtils.getConnection(dataSource);
            }

            @Override
            public void release(Connection connection) {
                DataSourceUtils.releaseConnection(connection, dataSource);
            }

            @Override
            public boolean isExternallyTransactional(Connection connection) {
                return DataSourceUtils.isConnectionTransactional(connection, dataSource);
            }
        };
    }

    @Bean
    @ConditionalOnMissingBean
    public FlystemFfiModuleRegistry flystemFfiModuleRegistry(ObjectProvider<FlystemFfiModule> modulesProvider) {
        List<FlystemFfiModule> modules = modulesProvider.orderedStream().toList();
        return new FlystemFfiModuleRegistry(modules);
    }

    @Bean
    @ConditionalOnMissingBean(FlystemFfiBridge.class)
    @ConditionalOnProperty(prefix = "flystem.ffi", name = "library-path")
    public FlystemFfiBridge flystemFfiBridgeFromPath(
            FlystemFfiProperties props,
            ConnectionProvider connectionProvider,
            ObjectProvider<ObjectMapper> objectMapperProvider,
            FlystemFfiUserProvider userProvider
    ) {
        ObjectMapper mapper = objectMapperProvider.getIfAvailable(ObjectMapper::new);
        return new FlystemFfiBridge(
                Path.of(props.getLibraryPath()),
                props.getBackend(),
                connectionProvider,
                mapper,
                userProvider
        );
    }

    @Bean
    @ConditionalOnMissingBean(FlystemFfiBridge.class)
    @ConditionalOnProperty(prefix = "flystem.ffi", name = "library-name")
    public FlystemFfiBridge flystemFfiBridgeFromName(
            FlystemFfiProperties props,
            FlystemFfiHostManager hostManager,
            ConnectionProvider connectionProvider,
            ObjectProvider<ObjectMapper> objectMapperProvider,
            FlystemFfiUserProvider userProvider
    ) {
        ObjectMapper mapper = objectMapperProvider.getIfAvailable(ObjectMapper::new);
        String libName = props.getLibraryName();
        if (hostManager.hostLib() != null) {
            return FlystemFfiBridge.fromHostManager(
                    libName,
                    libName,
                    hostManager,
                    props.getBackend(),
                    connectionProvider,
                    mapper,
                    userProvider
            );
        }
        return FlystemFfiBridge.fromLibraryName(
                libName,
                props.getBackend(),
                connectionProvider,
                mapper,
                userProvider
        );
    }

    @Bean
    @ConditionalOnMissingBean
    @ConditionalOnProperty(prefix = "flystem.ffi.runtime", name = "enabled", havingValue = "true", matchIfMissing = true)
    public FlystemRuntimeManager flystemRuntimeManager(
            FlystemFfiHostManager hostManager,
            ObjectProvider<FlystemFfiBridge> bridgeProvider,
            FlystemFfiModuleRegistry registry,
            SharedThreadBudget budget,
            FlystemFfiProperties props
    ) {
        FlystemFfiProperties.Runtime rt = props.getRuntime();
        FlystemFfiBridge fallback = registry.firstBridgeOrNull();
        if (fallback == null) {
            fallback = bridgeProvider.orderedStream().findFirst().orElse(null);
        }
        return new FlystemRuntimeManager(
                hostManager,
                fallback,
                budget,
                rt.getWorkerThreads(),
                rt.getMaxBlockingThreads(),
                rt.getKeepAliveSecs(),
                rt.getShutdownTimeoutMs()
        );
    }

    @Bean
    @ConditionalOnMissingBean
    @ConditionalOnClass(WebMvcConfigurer.class)
    @ConditionalOnProperty(prefix = "flystem.ffi.ui", name = "enabled", havingValue = "true")
    public FlystemFfiUiConfigurer flystemFfiUiConfigurer(FlystemFfiProperties props) {
        return new FlystemFfiUiConfigurer(props.getUi());
    }

    @Bean
    @ConditionalOnMissingBean
    @ConditionalOnClass(FlystemFfiHttpForwardFilter.class)
    @ConditionalOnProperty(prefix = "flystem.ffi.http", name = "enabled", havingValue = "true")
    public FlystemFfiHttpForwardFilter flystemFfiHttpForwardFilter(
            FlystemFfiModuleRegistry moduleRegistry,
            ObjectProvider<FlystemFfiBridge> bridgeProvider,
            FlystemFfiProperties props
    ) {
        FlystemFfiBridge fallback = moduleRegistry.firstBridgeOrNull();
        if (fallback == null) {
            fallback = bridgeProvider.orderedStream().findFirst().orElse(null);
        }
        return new FlystemFfiHttpForwardFilter(moduleRegistry, fallback, props.getHttp());
    }

    @Bean
    @ConditionalOnMissingBean(name = "flystemFfiSchemaInitializer")
    @ConditionalOnProperty(prefix = "flystem.ffi.schema", name = "auto-sync", havingValue = "true", matchIfMissing = true)
    public SmartInitializingSingleton flystemFfiSchemaInitializer(
            FlystemFfiModuleRegistry moduleRegistry,
            ObjectProvider<FlystemFfiBridge> bridgeProvider
    ) {
        return () -> {
            if (!moduleRegistry.isEmpty()) {
                moduleRegistry.syncAllSchemas();
            } else {
                bridgeProvider.orderedStream().forEach(FlystemFfiBridge::syncSchema);
            }
        };
    }
}
