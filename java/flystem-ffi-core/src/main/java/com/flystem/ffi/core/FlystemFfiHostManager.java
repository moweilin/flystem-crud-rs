package com.flystem.ffi.core;

import com.sun.jna.Library;
import com.sun.jna.Native;
import com.sun.jna.Platform;
import com.sun.jna.Pointer;
import com.sun.jna.WString;
import com.sun.jna.win32.StdCallLibrary;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.Enumeration;
import java.util.LinkedHashSet;
import java.util.Objects;
import java.util.Set;

/**
 * 进程级共享 Rust {@code dylib} 宿主管理器：
 * <ul>
 *   <li>支持两种打包形态：
 *       (1) 集中式专用 Native Bundle JAR（包含 {@code flystem_native_host} + {@code std-*} + 全部插件库）；
 *       (2) 分布式宿主 JAR + 各独立子模块 Starter JAR（各自携带统一 {@code rustc}+{@code Cargo.lock} 编译的插件库）；</li>
 *   <li>将宿主库、{@code std-*} 运行时库及全部插件库统一解压至同一个进程私有临时目录，
 *       并在 Windows 上调用 {@code SetDllDirectoryW} 使系统加载器零环境变量解析全部动态依赖；</li>
 *   <li>全局仅加载 1 次 {@code flystem_native_host}（持有唯一 1 个 Tokio Runtime），
 *       并在加载每个独立插件时强制校验 {@code flystem_module_abi_fingerprint()} == {@code flystem_host_abi_fingerprint()}。</li>
 * </ul>
 */
public final class FlystemFfiHostManager {

    public static final String HOST_LIBRARY_NAME = "flystem_native_host";
    private static final String HOST_MANIFEST_NAME = "host-manifest.txt";

    public interface NativeHostLib extends Library {
        String flystem_host_abi_fingerprint();

        int flystem_rt_init(
                int workerThreads,
                int maxBlockingThreads,
                long keepAliveSecs,
                FlystemFfiBridge.ThreadCountCallback threadCountCb,
                Pointer ctx
        );

        long flystem_rt_active_threads();

        void flystem_rt_shutdown(long timeoutMs);
    }

    public interface PluginAbiLib extends Library {
        String flystem_module_abi_fingerprint();
    }

    private interface Kernel32Ext extends StdCallLibrary {
        Kernel32Ext INSTANCE = Native.load("kernel32", Kernel32Ext.class);
        boolean SetDllDirectoryW(WString lpPathName);
    }

    private final Path sharedNativeDir;
    private volatile boolean hostInitialized;
    private volatile NativeHostLib hostLib;
    private volatile String hostAbiFingerprint;

    public FlystemFfiHostManager() {
        try {
            this.sharedNativeDir = Files.createTempDirectory("flystem-native-host-");
            this.sharedNativeDir.toFile().deleteOnExit();
        } catch (IOException e) {
            throw new IllegalStateException("Failed to create shared native temp directory", e);
        }
    }

    public Path sharedNativeDir() {
        return sharedNativeDir;
    }

    /**
     * 若类路径（集中式 Bundle JAR 或独立宿主 JAR）中存在 {@code flystem_native_host}，
     * 解压宿主库与 {@code std-*} 依赖库、注册原生库搜索路径并加载全局唯一宿主。
     */
    public synchronized boolean ensureHostLoaded() {
        if (hostInitialized) {
            return hostLib != null;
        }
        hostInitialized = true;

        String platformPrefix = Platform.RESOURCE_PREFIX;
        String baseRes = "META-INF/native/" + platformPrefix + "/";
        Set<String> hostFiles = readManifestFiles(baseRes + HOST_MANIFEST_NAME);
        String mappedHost = System.mapLibraryName(HOST_LIBRARY_NAME);
        hostFiles.add(mappedHost);

        Path extractedHost = null;
        for (String fileName : hostFiles) {
            Path extracted = extractResourceIfPresent("/" + baseRes + fileName, fileName);
            if (extracted != null && fileName.equals(mappedHost)) {
                extractedHost = extracted;
            }
        }

        if (extractedHost == null) {
            return false;
        }

        registerNativeSearchDir(sharedNativeDir);
        this.hostLib = Native.load(extractedHost.toAbsolutePath().toString(), NativeHostLib.class);
        this.hostAbiFingerprint = this.hostLib.flystem_host_abi_fingerprint();
        return true;
    }

    public NativeHostLib hostLib() {
        ensureHostLoaded();
        return hostLib;
    }

    public String hostAbiFingerprint() {
        ensureHostLoaded();
        return hostAbiFingerprint;
    }

    /**
     * 从类路径（无论在集中式 Bundle JAR 还是独立插件 Starter JAR 中）提取插件原生库到共享目录，
     * 并在宿主激活时强制校验插件 ABI 指纹与宿主完全一致。
     */
    public String resolveAndVerifyPlugin(String moduleName, String libraryName) {
        Objects.requireNonNull(libraryName, "libraryName must not be null");
        ensureHostLoaded();

        String mappedFile = System.mapLibraryName(libraryName.trim());
        String resourcePath = "/META-INF/native/" + Platform.RESOURCE_PREFIX + "/" + mappedFile;
        Path extracted = extractResourceIfPresent(resourcePath, mappedFile);
        String loadTarget = extracted != null ? extracted.toAbsolutePath().toString() : libraryName.trim();

        if (hostAbiFingerprint != null) {
            verifyPluginAbi(moduleName, loadTarget, hostAbiFingerprint);
        }
        return loadTarget;
    }

    public static void verifyPluginAbi(String moduleName, String loadTarget, String expectedHostFingerprint) {
        if (expectedHostFingerprint == null || expectedHostFingerprint.isBlank()) {
            return;
        }
        PluginAbiLib abiLib = Native.load(loadTarget, PluginAbiLib.class);
        String actual;
        try {
            actual = abiLib.flystem_module_abi_fingerprint();
        } catch (UnsatisfiedLinkError e) {
            throw new NativeAbiMismatchException(
                    moduleName,
                    expectedHostFingerprint,
                    "<missing flystem_module_abi_fingerprint symbol>"
            );
        }
        if (!expectedHostFingerprint.equals(actual)) {
            throw new NativeAbiMismatchException(moduleName, expectedHostFingerprint, actual);
        }
    }

    private Path extractResourceIfPresent(String resourcePath, String fileName) {
        ClassLoader cl = Thread.currentThread().getContextClassLoader();
        if (cl == null) {
            cl = FlystemFfiHostManager.class.getClassLoader();
        }
        String lookup = resourcePath.startsWith("/") ? resourcePath.substring(1) : resourcePath;
        try (InputStream in = cl.getResourceAsStream(lookup)) {
            if (in == null) {
                return null;
            }
            Path target = sharedNativeDir.resolve(fileName);
            if (!Files.exists(target)) {
                Files.copy(in, target, StandardCopyOption.REPLACE_EXISTING);
                target.toFile().deleteOnExit();
            }
            return target;
        } catch (IOException e) {
            throw new IllegalStateException("Failed to extract native library resource: " + resourcePath, e);
        }
    }

    private static Set<String> readManifestFiles(String manifestResource) {
        Set<String> files = new LinkedHashSet<>();
        ClassLoader cl = Thread.currentThread().getContextClassLoader();
        if (cl == null) {
            cl = FlystemFfiHostManager.class.getClassLoader();
        }
        try {
            Enumeration<URL> urls = cl.getResources(manifestResource);
            while (urls.hasMoreElements()) {
                try (BufferedReader br = new BufferedReader(
                        new InputStreamReader(urls.nextElement().openStream(), StandardCharsets.UTF_8))) {
                    String line;
                    while ((line = br.readLine()) != null) {
                        String trimmed = line.trim();
                        if (!trimmed.isEmpty() && !trimmed.startsWith("#")) {
                            files.add(trimmed);
                        }
                    }
                }
            }
        } catch (IOException ignored) {
        }
        return files;
    }

    private static void registerNativeSearchDir(Path dir) {
        String abs = dir.toAbsolutePath().toString();
        String existing = System.getProperty("jna.library.path", "");
        if (!existing.contains(abs)) {
            System.setProperty(
                    "jna.library.path",
                    existing.isBlank() ? abs : abs + java.io.File.pathSeparator + existing
            );
        }
        if (Platform.isWindows()) {
            Kernel32Ext.INSTANCE.SetDllDirectoryW(new WString(abs));
        }
    }
}
