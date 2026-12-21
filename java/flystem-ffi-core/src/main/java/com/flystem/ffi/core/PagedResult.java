package com.flystem.ffi.core;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonProperty;

import java.util.List;

/**
 * 通用强类型分页响应，与 Rust 侧 {@code flystem_seaorm_core::crud::PagedList<T>} 1:1 对齐。
 */
@JsonIgnoreProperties(ignoreUnknown = true)
public record PagedResult<T>(
        List<T> items,
        long total,
        long page,
        @JsonProperty("page_size") long pageSize
) {
}
