package com.flystem.demo.service;

import com.flystem.demo.entity.BorrowOrderEntity;
import com.flystem.demo.repository.BorrowOrderJpaRepository;
import com.flystem.ffi.flystem_catalog_ffi.BookClient;
import org.springframework.stereotype.Service;
import org.springframework.transaction.annotation.Transactional;

import java.time.Instant;
import java.util.UUID;

/**
 * 混合持久化演示服务：
 * Rust 负责管理 {@code demo_books}（Java 侧零重复 Entity），Java JPA 负责管理 {@code java_borrow_orders}；
 * 两者在同一个 Spring {@code @Transactional} 事务连接内协同写入并原子回滚。
 */
@Service
public class BookHybridService {

    public record HybridResult(UUID bookId, UUID orderId, String title, String borrower) {}

    private final BookClient bookClient;
    private final BorrowOrderJpaRepository borrowOrderJpaRepository;

    public BookHybridService(BookClient bookClient, BorrowOrderJpaRepository borrowOrderJpaRepository) {
        this.bookClient = bookClient;
        this.borrowOrderJpaRepository = borrowOrderJpaRepository;
    }

    @Transactional
    public HybridResult createBookViaRustAndOrderViaJpa(
            String title,
            String author,
            double price,
            String borrower,
            UUID actorId,
            boolean forceRollback
    ) {
        // 1. 通道 A：通过强类型 BookClient 在当前 Java 事务连接上写入 demo_books
        BookClient.Model created = bookClient.create(
                new BookClient.CreateRequest(title, author, price, true),
                actorId
        );
        UUID bookId = created.id();

        // 2. 同一事务内：Java JPA 写入归属 Java 侧的 java_borrow_orders
        BorrowOrderEntity order = new BorrowOrderEntity();
        order.setId(UUID.randomUUID());
        order.setBookId(bookId);
        order.setBorrower(borrower);
        order.setCreatedAt(Instant.now());
        borrowOrderJpaRepository.saveAndFlush(order);

        if (forceRollback) {
            throw new IllegalStateException("Simulated rollback after Rust FFI + JPA hybrid write");
        }
        return new HybridResult(bookId, order.getId(), created.title(), borrower);
    }

    /**
     * 验证外层 Spring {@code @Transactional} 包含 Rust 内部 {@code batchTx}（SeaORM {@code db.begin()}）的 Savepoint 嵌套事务：
     * <ul>
     *   <li>{@code rustSubRollback = true, outerRollback = false}：仅回滚 Rust 子事务，外层 Java JPA 订单仍正常提交；</li>
     *   <li>{@code rustSubRollback = false, outerRollback = true}：Rust 子事务提交 Savepoint 后，外层抛异常，Java JPA 与 Rust 写入一并原子回滚。</li>
     * </ul>
     */
    @Transactional
    public UUID outerTransactionWithNestedRustBatchTx(
            String borrower,
            UUID actorId,
            boolean rustSubRollback,
            boolean outerRollback
    ) {
        BorrowOrderEntity order = new BorrowOrderEntity();
        order.setId(UUID.randomUUID());
        order.setBookId(UUID.randomUUID());
        order.setBorrower(borrower);
        order.setCreatedAt(Instant.now());
        borrowOrderJpaRepository.saveAndFlush(order);

        bookClient.batchTx(
                new BookClient.BatchTxRequest("Nested 1", "Nested 2", "Savepoint", rustSubRollback),
                actorId
        );

        if (outerRollback) {
            throw new IllegalStateException("Simulated outer Spring @Transactional rollback");
        }
        return order.getId();
    }
}
