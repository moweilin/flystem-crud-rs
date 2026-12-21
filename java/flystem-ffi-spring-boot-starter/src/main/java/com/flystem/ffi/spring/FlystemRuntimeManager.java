package com.flystem.ffi.spring;

import com.flystem.ffi.core.FlystemFfiBridge;
import com.flystem.ffi.core.FlystemFfiHostManager;
import com.flystem.ffi.core.SharedThreadBudget;
import com.sun.jna.Pointer;
import jakarta.annotation.PostConstruct;
import jakarta.annotation.PreDestroy;

/**
 * 通道 B：由 Spring 生命周期全局唯一托管 Rust Tokio Runtime 的启停，
 * 并通过 JNA {@code ThreadCountCallback} 将 Rust 线程数实时同步至 {@link SharedThreadBudget}。
 *
 * <p>当存在共享宿主 {@code flystem_native_host} 时，仅对宿主初始化 1 次 Tokio Runtime，
 * 所有动态链接该宿主的独立插件模块自动共享同一个 Tokio Runtime；无宿主时回退至单模块 {@link FlystemFfiBridge}。
 */
public final class FlystemRuntimeManager {

    private final FlystemFfiHostManager.NativeHostLib hostLib;
    private final FlystemFfiBridge fallbackBridge;
    private final SharedThreadBudget budget;
    private final int workerThreads;
    private final int maxBlockingThreads;
    private final long keepAliveSecs;
    private final long shutdownTimeoutMs;

    // 强引用持有回调对象，防止 JVM GC 回收导致 Rust 回调悬垂指针
    private FlystemFfiBridge.ThreadCountCallback callbackRef;

    public FlystemRuntimeManager(
            FlystemFfiHostManager hostManager,
            FlystemFfiBridge fallbackBridge,
            SharedThreadBudget budget,
            int workerThreads,
            int maxBlockingThreads,
            long keepAliveSecs,
            long shutdownTimeoutMs
    ) {
        this.hostLib = hostManager != null ? hostManager.hostLib() : null;
        this.fallbackBridge = fallbackBridge;
        this.budget = budget;
        this.workerThreads = workerThreads;
        this.maxBlockingThreads = maxBlockingThreads;
        this.keepAliveSecs = keepAliveSecs;
        this.shutdownTimeoutMs = shutdownTimeoutMs;
    }

    public FlystemRuntimeManager(
            FlystemFfiBridge bridge,
            SharedThreadBudget budget,
            int workerThreads,
            int maxBlockingThreads,
            long keepAliveSecs,
            long shutdownTimeoutMs
    ) {
        this(null, bridge, budget, workerThreads, maxBlockingThreads, keepAliveSecs, shutdownTimeoutMs);
    }

    public boolean isUsingSharedHost() {
        return hostLib != null;
    }

    @PostConstruct
    public void start() {
        this.callbackRef = (ctx, activeThreads) ->
                budget.onRustThreadsChanged((int) Math.min(Integer.MAX_VALUE, activeThreads));
        int rc;
        if (hostLib != null) {
            rc = hostLib.flystem_rt_init(
                    workerThreads,
                    maxBlockingThreads,
                    keepAliveSecs,
                    this.callbackRef,
                    Pointer.NULL
            );
        } else if (fallbackBridge != null) {
            rc = fallbackBridge.nativeLib().flystem_rt_init(
                    workerThreads,
                    maxBlockingThreads,
                    keepAliveSecs,
                    this.callbackRef,
                    Pointer.NULL
            );
        } else {
            return;
        }
        if (rc != 0) {
            throw new IllegalStateException("flystem_rt_init failed with code " + rc);
        }
    }

    public long rustActiveThreads() {
        if (hostLib != null) {
            return hostLib.flystem_rt_active_threads();
        }
        if (fallbackBridge != null) {
            return fallbackBridge.nativeLib().flystem_rt_active_threads();
        }
        return 0L;
    }

    @PreDestroy
    public void stop() {
        if (hostLib != null) {
            hostLib.flystem_rt_shutdown(shutdownTimeoutMs);
        } else if (fallbackBridge != null) {
            fallbackBridge.nativeLib().flystem_rt_shutdown(shutdownTimeoutMs);
        }
        this.callbackRef = null;
    }
}
