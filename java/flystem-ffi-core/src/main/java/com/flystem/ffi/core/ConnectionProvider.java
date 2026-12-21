package com.flystem.ffi.core;

import java.sql.Connection;
import java.sql.SQLException;

/**
 * JDBC 连接获取与归还 SPI（框架无关；Spring 侧由 {@code DataSourceUtils} 实现以无缝复用 {@code @Transactional}）。
 */
@FunctionalInterface
public interface ConnectionProvider {

    Connection acquire() throws SQLException;

    default void release(Connection connection) {
        // 默认不关闭（由调用方或事务管理器托管）
    }

    /**
     * 当前连接是否已由外部事务管理器（如 Spring {@code @Transactional}）托管。
     * 返回 {@code false} 时，SeaORM 通过 {@code ProxyDatabase} 发起的 {@code begin/commit/rollback}
     * 将直接作用于底层 JDBC 连接。
     */
    default boolean isExternallyTransactional(Connection connection) {
        return false;
    }
}
