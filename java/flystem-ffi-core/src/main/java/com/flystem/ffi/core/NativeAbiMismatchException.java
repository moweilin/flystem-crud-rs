package com.flystem.ffi.core;

/**
 * 当独立 Rust 插件模块与共享宿主 {@code flystem_native_host} 的编译期 ABI 指纹
 *（{@code rustc} 版本、目标平台、{@code Cargo.lock} 底座版本或 {@code user-id-*}/{@code tenant-id-*} feature）
 * 不一致时，在加载期立即抛出的 Fail-Fast 异常，杜绝静默 ABI 不匹配导致的内存破坏或段错误。
 */
public final class NativeAbiMismatchException extends RuntimeException {

    private final String moduleName;
    private final String hostFingerprint;
    private final String moduleFingerprint;

    public NativeAbiMismatchException(String moduleName, String hostFingerprint, String moduleFingerprint) {
        super("Native ABI fingerprint mismatch for module `" + moduleName + "`!\n"
                + "  Host   : " + hostFingerprint + "\n"
                + "  Module : " + moduleFingerprint + "\n"
                + "请使用与 flystem-native-host 一致的 rust-toolchain.toml、Cargo.lock 及 user-id-*/tenant-id-* features 重新编译该模块。");
        this.moduleName = moduleName;
        this.hostFingerprint = hostFingerprint;
        this.moduleFingerprint = moduleFingerprint;
    }

    public String getModuleName() {
        return moduleName;
    }

    public String getHostFingerprint() {
        return hostFingerprint;
    }

    public String getModuleFingerprint() {
        return moduleFingerprint;
    }
}
