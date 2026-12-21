package com.flystem.ffi.spring;

import org.springframework.boot.context.properties.ConfigurationProperties;

import java.util.ArrayList;
import java.util.List;

/**
 * {@code flystem.ffi.*} 统一配置属性。
 */
@ConfigurationProperties(prefix = "flystem.ffi")
public class FlystemFfiProperties {

    private String libraryPath;
    private String libraryName;
    private String backend = "postgres";
    private Auth auth = new Auth();
    private Budget budget = new Budget();
    private Runtime runtime = new Runtime();
    private Http http = new Http();
    private Schema schema = new Schema();
    private Ui ui = new Ui();

    public String getLibraryPath() { return libraryPath; }
    public void setLibraryPath(String libraryPath) { this.libraryPath = libraryPath; }

    public String getLibraryName() { return libraryName; }
    public void setLibraryName(String libraryName) { this.libraryName = libraryName; }

    public String getBackend() { return backend; }
    public void setBackend(String backend) { this.backend = backend; }

    public Auth getAuth() { return auth; }
    public void setAuth(Auth auth) { this.auth = auth; }

    public Budget getBudget() { return budget; }
    public void setBudget(Budget budget) { this.budget = budget; }

    public Runtime getRuntime() { return runtime; }
    public void setRuntime(Runtime runtime) { this.runtime = runtime; }

    public Http getHttp() { return http; }
    public void setHttp(Http http) { this.http = http; }

    public Schema getSchema() { return schema; }
    public void setSchema(Schema schema) { this.schema = schema; }

    public Ui getUi() { return ui; }
    public void setUi(Ui ui) { this.ui = ui; }

    public static class Auth {
        /** 是否强制要求鉴权（透传给 Rust FfiAuthContext.auth_required） */
        private boolean required = false;

        public boolean isRequired() { return required; }
        public void setRequired(boolean required) { this.required = required; }
    }

    public static class Budget {
        private int total = 200;
        private int javaCore = 16;
        private int minJava = 4;
        private int queueCapacity = 256;

        public int getTotal() { return total; }
        public void setTotal(int total) { this.total = total; }

        public int getJavaCore() { return javaCore; }
        public void setJavaCore(int javaCore) { this.javaCore = javaCore; }

        public int getMinJava() { return minJava; }
        public void setMinJava(int minJava) { this.minJava = minJava; }

        public int getQueueCapacity() { return queueCapacity; }
        public void setQueueCapacity(int queueCapacity) { this.queueCapacity = queueCapacity; }
    }

    public static class Runtime {
        private boolean enabled = true;
        private int workerThreads = 4;
        private int maxBlockingThreads = 32;
        private long keepAliveSecs = 15;
        private long shutdownTimeoutMs = 5000;

        public boolean isEnabled() { return enabled; }
        public void setEnabled(boolean enabled) { this.enabled = enabled; }

        public int getWorkerThreads() { return workerThreads; }
        public void setWorkerThreads(int workerThreads) { this.workerThreads = workerThreads; }

        public int getMaxBlockingThreads() { return maxBlockingThreads; }
        public void setMaxBlockingThreads(int maxBlockingThreads) { this.maxBlockingThreads = maxBlockingThreads; }

        public long getKeepAliveSecs() { return keepAliveSecs; }
        public void setKeepAliveSecs(long keepAliveSecs) { this.keepAliveSecs = keepAliveSecs; }

        public long getShutdownTimeoutMs() { return shutdownTimeoutMs; }
        public void setShutdownTimeoutMs(long shutdownTimeoutMs) { this.shutdownTimeoutMs = shutdownTimeoutMs; }
    }

    public static class Ui {
        /** 是否启用同源静态页面托管与 SPA Fallback（默认 false，按需开启） */
        private boolean enabled = false;
        /** 页面挂载子路径前缀（默认 /rust-ui，与 /api/** 同源零跨域） */
        private String pathPrefix = "/rust-ui";
        /** 静态资源目录（默认 classpath:/static/rust-ui/，也可指向 file:./web/build/） */
        private String resourceLocation = "classpath:/static/rust-ui/";
        /** SPA 入口文件名（默认 index.html） */
        private String indexFile = "index.html";

        public boolean isEnabled() { return enabled; }
        public void setEnabled(boolean enabled) { this.enabled = enabled; }

        public String getPathPrefix() { return pathPrefix; }
        public void setPathPrefix(String pathPrefix) { this.pathPrefix = pathPrefix; }

        public String getResourceLocation() { return resourceLocation; }
        public void setResourceLocation(String resourceLocation) { this.resourceLocation = resourceLocation; }

        public String getIndexFile() { return indexFile; }
        public void setIndexFile(String indexFile) { this.indexFile = indexFile; }
    }

    public static class Schema {
        /** 是否在 Spring 启动期自动调用 Rust sync_schema 创建缺失的表（默认 true，消除 Java 侧重复 @Entity） */
        private boolean autoSync = true;

        public boolean isAutoSync() { return autoSync; }
        public void setAutoSync(boolean autoSync) { this.autoSync = autoSync; }
    }

    public static class Http {
        /** 是否启用无 Client 进程内 Axum HTTP-over-FFI 直通转发（默认 false，按需开启） */
        private boolean enabled = false;
        /** 转发路径前缀白名单（如 ["/api/rust", "/api/book"]） */
        private List<String> pathPrefixes = new ArrayList<>();
        /** 转发前是否剥离命中的前缀（默认 false，原样保留完整路径） */
        private boolean stripPrefix = false;

        public boolean isEnabled() { return enabled; }
        public void setEnabled(boolean enabled) { this.enabled = enabled; }

        public List<String> getPathPrefixes() { return pathPrefixes; }
        public void setPathPrefixes(List<String> pathPrefixes) { this.pathPrefixes = pathPrefixes; }

        public boolean isStripPrefix() { return stripPrefix; }
        public void setStripPrefix(boolean stripPrefix) { this.stripPrefix = stripPrefix; }
    }
}
