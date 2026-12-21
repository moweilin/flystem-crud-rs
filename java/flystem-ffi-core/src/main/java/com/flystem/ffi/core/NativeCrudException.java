package com.flystem.ffi.core;

/**
 * Rust FFI 统一业务/协议异常，携带跨语言错误码（如 {@code UNAUTHORIZED}、{@code FORBIDDEN}、{@code NOT_FOUND}、{@code BAD_REQUEST}、{@code CONFLICT}）。
 */
public final class NativeCrudException extends RuntimeException {

    private final String code;
    private final String rawMessage;

    public NativeCrudException(String code, String message) {
        super(code + ": " + message);
        this.code = code == null ? "INTERNAL" : code;
        this.rawMessage = message == null ? "" : message;
    }

    public String getCode() {
        return code;
    }

    public String getRawMessage() {
        return rawMessage;
    }
}
