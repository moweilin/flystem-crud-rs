package com.flystem.ffi.core;

import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * 跨语言共享线程总配额控制器：
 * Java 线程池与 Rust Tokio Runtime 共享同一总限额（例如 {@code totalBudget = 200}）。
 * 当 Rust 线程数上升（如 10）时自动将 Java 线程池上限缩为 190；
 * 当 Rust 空闲回收线程降至 8 时自动将 Java 线程池上限回升至 192。
 */
public final class SharedThreadBudget implements AutoCloseable {

    public record BudgetSnapshot(
            int totalBudget,
            int rustActiveThreads,
            int javaMaxPoolSize,
            int javaCorePoolSize,
            int javaCurrentPoolSize,
            int javaActiveThreads
    ) {}

    private final int totalBudget;
    private final int minJavaThreads;
    private final int desiredJavaCore;
    private final ThreadPoolExecutor javaExecutor;
    private volatile int rustActiveThreads = 0;

    public SharedThreadBudget(int totalBudget, int desiredJavaCore, int minJavaThreads, int queueCapacity) {
        if (totalBudget < 2) {
            throw new IllegalArgumentException("totalBudget must be >= 2");
        }
        this.totalBudget = totalBudget;
        this.minJavaThreads = Math.max(1, Math.min(minJavaThreads, totalBudget));
        this.desiredJavaCore = Math.max(this.minJavaThreads, Math.min(desiredJavaCore, totalBudget));

        AtomicInteger seq = new AtomicInteger(1);
        ThreadFactory factory = r -> {
            Thread t = new Thread(r, "flystem-java-worker-" + seq.getAndIncrement());
            t.setDaemon(true);
            return t;
        };
        this.javaExecutor = new ThreadPoolExecutor(
                this.desiredJavaCore,
                this.totalBudget,
                30L,
                TimeUnit.SECONDS,
                new LinkedBlockingQueue<>(Math.max(16, queueCapacity)),
                factory,
                new ThreadPoolExecutor.CallerRunsPolicy()
        );
        this.javaExecutor.allowCoreThreadTimeOut(true);
    }

    /**
     * 由 Rust Tokio {@code on_thread_start} / {@code on_thread_stop} 实时回调，
     * 严格按序动态调节 Java {@link ThreadPoolExecutor} 的 core/max 配额。
     */
    public synchronized void onRustThreadsChanged(int newRustActiveThreads) {
        int clampedRust = Math.max(0, newRustActiveThreads);
        this.rustActiveThreads = clampedRust;

        int newJavaMax = Math.max(minJavaThreads, totalBudget - clampedRust);
        int currentMax = javaExecutor.getMaximumPoolSize();
        int targetCore = Math.min(desiredJavaCore, newJavaMax);

        if (newJavaMax < currentMax) {
            // 缩容（例如 200 -> 190）：先降 core，再降 max
            if (javaExecutor.getCorePoolSize() > targetCore) {
                javaExecutor.setCorePoolSize(targetCore);
            }
            javaExecutor.setMaximumPoolSize(newJavaMax);
        } else if (newJavaMax > currentMax) {
            // 扩容（例如 190 -> 192）：先升 max，再按需恢复 core
            javaExecutor.setMaximumPoolSize(newJavaMax);
            if (javaExecutor.getCorePoolSize() < targetCore) {
                javaExecutor.setCorePoolSize(targetCore);
            }
        }
    }

    public ThreadPoolExecutor executor() {
        return javaExecutor;
    }

    public BudgetSnapshot snapshot() {
        return new BudgetSnapshot(
                totalBudget,
                rustActiveThreads,
                javaExecutor.getMaximumPoolSize(),
                javaExecutor.getCorePoolSize(),
                javaExecutor.getPoolSize(),
                javaExecutor.getActiveCount()
        );
    }

    @Override
    public void close() {
        javaExecutor.shutdown();
    }
}
