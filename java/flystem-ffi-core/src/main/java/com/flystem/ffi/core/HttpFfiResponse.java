package com.flystem.ffi.core;

import java.util.List;

/**
 * 进程内 Axum Router-over-FFI 返回的原始 HTTP 响应信封。
 */
public record HttpFfiResponse(
        int status,
        List<List<String>> headers,
        byte[] body
) {
}
