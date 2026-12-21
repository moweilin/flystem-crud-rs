package com.flystem.demo.entity;

import jakarta.persistence.Column;
import jakarta.persistence.Entity;
import jakarta.persistence.Id;
import jakarta.persistence.Table;

import java.time.Instant;
import java.util.UUID;

/**
 * 仅归属 Java 侧的借阅订单实体（表 {@code java_borrow_orders}）。
 *
 * <p>Rust 领域表（{@code demo_books}、{@code demo_reading_notes}）完全由 Rust 启动期经
 * {@code sync_schema} 自动建表与维护，Java 端不再手写任何重复实体；
 * 本实体用于演示 Java JPA 与 Rust FFI 在同一个 {@code @Transactional} 中跨表原子提交与回滚。
 */
@Entity
@Table(name = "java_borrow_orders")
public class BorrowOrderEntity {

    @Id
    @Column(name = "id", nullable = false, updatable = false)
    private UUID id;

    @Column(name = "book_id", nullable = false)
    private UUID bookId;

    @Column(name = "borrower", nullable = false)
    private String borrower;

    @Column(name = "created_at", nullable = false)
    private Instant createdAt;

    public UUID getId() { return id; }
    public void setId(UUID id) { this.id = id; }

    public UUID getBookId() { return bookId; }
    public void setBookId(UUID bookId) { this.bookId = bookId; }

    public String getBorrower() { return borrower; }
    public void setBorrower(String borrower) { this.borrower = borrower; }

    public Instant getCreatedAt() { return createdAt; }
    public void setCreatedAt(Instant createdAt) { this.createdAt = createdAt; }
}
