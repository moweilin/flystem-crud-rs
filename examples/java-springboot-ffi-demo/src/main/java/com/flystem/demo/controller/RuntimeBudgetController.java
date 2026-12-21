package com.flystem.demo.controller;

import com.flystem.demo.service.BookHybridService;
import com.flystem.ffi.core.SharedThreadBudget;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.PostMapping;
import org.springframework.web.bind.annotation.RequestBody;
import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.RestController;

import java.util.UUID;

/**
 * 与 {@code /api/book/**} / {@code /api/reading_note/**}（由 starter 动态注册并直通 Rust）和平共处的标准 Java Controller：
 * <ul>
 *   <li>{@code GET /api/runtime/budget}：实时观测 Java + Rust 共享线程配额（200 ↔ 190 ↔ 192）；</li>
 *   <li>{@code POST /api/hybrid/borrow}：演示 Rust FFI ({@code demo_books}) + Java JPA ({@code java_borrow_orders}) 同事务协同写入。</li>
 * </ul>
 */
@RestController
@RequestMapping("/api")
public class RuntimeBudgetController {

    public record HybridBorrowRequest(
            String title,
            String author,
            double price,
            String borrower,
            UUID actorId,
            boolean forceRollback
    ) {}

    private final SharedThreadBudget budget;
    private final BookHybridService hybridService;

    public RuntimeBudgetController(SharedThreadBudget budget, BookHybridService hybridService) {
        this.budget = budget;
        this.hybridService = hybridService;
    }

    @GetMapping("/runtime/budget")
    public SharedThreadBudget.BudgetSnapshot budget() {
        return budget.snapshot();
    }

    @PostMapping("/hybrid/borrow")
    public BookHybridService.HybridResult createHybrid(@RequestBody HybridBorrowRequest req) {
        return hybridService.createBookViaRustAndOrderViaJpa(
                req.title(),
                req.author(),
                req.price(),
                req.borrower(),
                req.actorId(),
                req.forceRollback()
        );
    }
}
