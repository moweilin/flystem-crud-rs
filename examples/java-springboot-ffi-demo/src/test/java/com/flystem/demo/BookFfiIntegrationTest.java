package com.flystem.demo;

import com.fasterxml.jackson.databind.JsonNode;
import com.flystem.demo.repository.BorrowOrderJpaRepository;
import com.flystem.demo.service.BookHybridService;
import com.flystem.ffi.core.FfiAuthContext;
import com.flystem.ffi.core.FlystemFfiBridge;
import com.flystem.ffi.core.FlystemFfiHostManager;
import com.flystem.ffi.core.NativeAbiMismatchException;
import com.flystem.ffi.core.NativeCrudException;
import com.flystem.ffi.core.SharedThreadBudget;
import com.flystem.ffi.flystem_catalog_ffi.BookClient;
import com.flystem.ffi.flystem_note_ffi.ReadingNoteClient;
import com.flystem.ffi.spring.FlystemFfiModuleRegistry;
import com.flystem.ffi.spring.FlystemRuntimeManager;
import org.junit.jupiter.api.Test;
import org.springframework.beans.factory.annotation.Autowired;
import org.springframework.beans.factory.annotation.Qualifier;
import org.springframework.boot.test.autoconfigure.web.servlet.AutoConfigureMockMvc;
import org.springframework.boot.test.context.SpringBootTest;
import org.springframework.http.MediaType;
import org.springframework.test.web.servlet.MockMvc;

import java.util.List;
import java.util.Map;
import java.util.UUID;

import static org.assertj.core.api.Assertions.assertThat;
import static org.assertj.core.api.Assertions.assertThatThrownBy;
import static org.springframework.test.web.servlet.request.MockMvcRequestBuilders.get;
import static org.springframework.test.web.servlet.request.MockMvcRequestBuilders.post;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.jsonPath;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.status;

@SpringBootTest
@AutoConfigureMockMvc
class BookFfiIntegrationTest {

    @Autowired
    private MockMvc mockMvc;

    @Autowired
    @Qualifier("flystemBridge_flystem_catalog_ffi")
    private FlystemFfiBridge bridge;

    @Autowired
    private FlystemFfiHostManager hostManager;

    @Autowired
    private FlystemFfiModuleRegistry moduleRegistry;

    @Autowired
    private FlystemRuntimeManager runtimeManager;

    @Autowired
    private BookClient bookClient;

    @Autowired
    private ReadingNoteClient readingNoteClient;

    @Autowired
    private BorrowOrderJpaRepository borrowOrderJpaRepository;

    @Autowired
    private BookHybridService bookHybridService;

    @Test
    void hybridTransactionCommitsAndRollsBackAtomically() {
        UUID actorId = UUID.randomUUID();
        BookHybridService.HybridResult committed = bookHybridService.createBookViaRustAndOrderViaJpa(
                "Rust + Spring Boot Hybrid",
                "Flystem",
                99.0,
                "Alice",
                actorId,
                false
        );
        assertThat(bookClient.get(committed.bookId()).createdBy())
                .isEqualTo(actorId);
        assertThat(borrowOrderJpaRepository.findById(committed.orderId())).isPresent();

        long booksBeforeRollback = bookClient.count(Map.of());
        long ordersBeforeRollback = borrowOrderJpaRepository.count();
        assertThatThrownBy(() -> bookHybridService.createBookViaRustAndOrderViaJpa(
                "Will Rollback",
                "Flystem",
                50.0,
                "Bob",
                actorId,
                true
        )).isInstanceOf(IllegalStateException.class);
        // Rust 写入的 demo_books 与 Java JPA 写入的 java_borrow_orders 必须同时回滚
        assertThat(bookClient.count(Map.of())).isEqualTo(booksBeforeRollback);
        assertThat(borrowOrderJpaRepository.count()).isEqualTo(ordersBeforeRollback);
    }

    @Test
    void directProxyRoutesForwardApiBookToRust() throws Exception {
        mockMvc.perform(post("/api/book")
                        .contentType(MediaType.APPLICATION_JSON)
                        .content("""
                                {"title":"Direct Proxy Book","author":"Catalog","price":42.5,"enabled":true}
                                """))
                .andExpect(status().isCreated())
                .andExpect(jsonPath("$.title").value("Direct Proxy Book"))
                .andExpect(jsonPath("$.price").value(42.5));

        mockMvc.perform(get("/api/book?page=1&page_size=10"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.items").isArray());

        mockMvc.perform(get("/api/runtime/budget"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.totalBudget").value(200));
    }

    @Test
    void rustDispatchEnforcesJavaPassedFfiAuthContext() {
        UUID userId = UUID.randomUUID();

        // 1. authRequired=true 且未登录 -> UNAUTHORIZED
        assertThatThrownBy(() -> bridge.callWithAuth(
                "book", "list", null, FfiAuthContext.unauthenticatedRequired(), Map.of("page", 1, "page_size", 5)
        )).isInstanceOf(NativeCrudException.class)
                .extracting(e -> ((NativeCrudException) e).getCode())
                .isEqualTo("UNAUTHORIZED");

        // 2. 仅有 demo:book:read 权限 -> 读放行、写 FORBIDDEN
        FfiAuthContext reader = FfiAuthContext.ofUser(
                true, userId, "reader", null, false, List.of("book_reader"), List.of("demo:book:read")
        );
        JsonNode page = bridge.callWithAuth("book", "list", null, reader, Map.of("page", 1, "page_size", 5));
        assertThat(page.path("items").isArray()).isTrue();

        assertThatThrownBy(() -> bridge.callWithAuth(
                "book", "create", null, reader, Map.of("title", "Denied", "author", "Reader")
        )).isInstanceOf(NativeCrudException.class)
                .extracting(e -> ((NativeCrudException) e).getCode())
                .isEqualTo("FORBIDDEN");

        // 3. 拥有 demo:book:write 权限 -> 写放行且自动回填 created_by = userId
        FfiAuthContext writer = FfiAuthContext.ofUser(
                true, userId, "writer", null, false, List.of("editor"), List.of("demo:book:write")
        );
        JsonNode created = bridge.callWithAuth(
                "book", "create", null, writer, Map.of("title", "Allowed", "author", "Writer", "price", 19.9)
        );
        assertThat(created.path("created_by").asText()).isEqualTo(userId.toString());
        assertThat(bookClient.get(UUID.fromString(created.path("id").asText())).title())
                .isEqualTo("Allowed");
    }

    @Test
    void sharedThreadBudgetDynamicallyRebalances200To190To192To200() {
        try (SharedThreadBudget budget = new SharedThreadBudget(200, 16, 4, 64)) {
            assertThat(budget.snapshot().javaMaxPoolSize()).isEqualTo(200);

            budget.onRustThreadsChanged(10);
            assertThat(budget.snapshot().rustActiveThreads()).isEqualTo(10);
            assertThat(budget.snapshot().javaMaxPoolSize()).isEqualTo(190);

            budget.onRustThreadsChanged(8);
            assertThat(budget.snapshot().rustActiveThreads()).isEqualTo(8);
            assertThat(budget.snapshot().javaMaxPoolSize()).isEqualTo(192);

            budget.onRustThreadsChanged(0);
            assertThat(budget.snapshot().rustActiveThreads()).isEqualTo(0);
            assertThat(budget.snapshot().javaMaxPoolSize()).isEqualTo(200);
        }
    }

    @Test
    void embeddedSameOriginUiSupportsSpaFallback() throws Exception {
        mockMvc.perform(get("/rust-ui/"))
                .andExpect(status().isOk())
                .andExpect(result -> assertThat(result.getResponse().getForwardedUrl())
                        .isEqualTo("/rust-ui/index.html"));

        mockMvc.perform(get("/rust-ui/index.html"))
                .andExpect(status().isOk())
                .andExpect(result -> assertThat(result.getResponse().getContentAsString())
                        .contains("Flystem Rust FFI"));

        // SPA 前端子路由（如 /rust-ui/book、/rust-ui/book/123）自动回退到 index.html
        mockMvc.perform(get("/rust-ui/book"))
                .andExpect(status().isOk())
                .andExpect(result -> assertThat(result.getResponse().getContentAsString())
                        .contains("Flystem Rust FFI"));

        mockMvc.perform(get("/rust-ui/book/123"))
                .andExpect(status().isOk())
                .andExpect(result -> assertThat(result.getResponse().getContentAsString())
                        .contains("Flystem Rust FFI"));

        // 缺失的静态文件（带扩展名）返回 404，不误回退为 HTML
        mockMvc.perform(get("/rust-ui/missing.js"))
                .andExpect(status().isNotFound());
    }

    @Test
    void ffiOnlyReadingNoteEntityWorksViaDirectProxyAndGeneratedClient() throws Exception {
        UUID bookId = UUID.randomUUID();
        UUID actorId = UUID.randomUUID();

        // 1. catalog-ffi 模块的 /api/_meta 暴露 book，且 FlystemFfiModuleRegistry 注册了 2 个独立插件模块
        assertThat(moduleRegistry.modules()).hasSize(2);
        mockMvc.perform(get("/api/_meta"))
                .andExpect(status().isOk())
                .andExpect(result -> {
                    String body = result.getResponse().getContentAsString();
                    assertThat(body).contains("\"domain\":\"book\"");
                });

        // 2. 直通路由 POST/GET /api/reading_note
        mockMvc.perform(post("/api/reading_note")
                        .contentType(MediaType.APPLICATION_JSON)
                        .content("""
                                {"book_id":"%s","content":"FFI-only entity via proxy","rating":5}
                                """.formatted(bookId)))
                .andExpect(status().isCreated())
                .andExpect(jsonPath("$.book_id").value(bookId.toString()))
                .andExpect(jsonPath("$.rating").value(5));

        mockMvc.perform(get("/api/reading_note?page=1&page_size=10"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.items").isArray());

        // 3. 生成的强类型 ReadingNoteClient 直接调用 CRUD
        ReadingNoteClient.Model created = readingNoteClient.create(
                new ReadingNoteClient.CreateRequest(bookId, "Created via generated client", null),
                actorId
        );
        UUID noteId = created.id();
        assertThat(created.rating()).isEqualTo(5);
        assertThat(created.createdBy()).isEqualTo(actorId);

        ReadingNoteClient.Model fetched = readingNoteClient.get(noteId);
        assertThat(fetched.content()).isEqualTo("Created via generated client");
        assertThat(readingNoteClient.list(1, 10).items()).isNotEmpty();

        readingNoteClient.delete(noteId, actorId);
    }

    @Test
    void axumHttpPassthroughAndCustomServiceBatchTxWorkEndToEnd() throws Exception {
        UUID principalUserId = UUID.randomUUID();
        record DemoUserPrincipal(UUID userId, String username)
                implements java.security.Principal, com.flystem.ffi.core.FfiUserPrincipal {
            @Override
            public String getName() {
                return username;
            }

            @Override
            public Object getFfiUserId() {
                return userId;
            }
        }

        // 1. Axum 自定义路由 /api/rust/ping + FfiUserPrincipal 零反射透传
        mockMvc.perform(get("/api/rust/ping")
                        .with(req -> {
                            req.setUserPrincipal(new DemoUserPrincipal(principalUserId, "alice"));
                            req.addUserRole("ADMIN");
                            return req;
                        }))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.engine").value("axum-over-ffi"))
                .andExpect(jsonPath("$.user_id").value(principalUserId.toString()))
                .andExpect(jsonPath("$.username").value("alice"))
                .andExpect(jsonPath("$.is_admin").value(true));

        // 2. HTTP /api/book/batch-tx（由 SeaORM 自主管理事务：提交 + 回滚）
        long totalBeforeHttp = bookClient.list(1, 100).total();
        mockMvc.perform(post("/api/book/batch-tx")
                        .contentType(MediaType.APPLICATION_JSON)
                        .content("""
                                {"first_title":"Http Tx 1","second_title":"Http Tx 2","author":"SeaORM","force_rollback":false}
                                """))
                .andExpect(status().isCreated())
                .andExpect(jsonPath("$.committed").value(true));
        assertThat(bookClient.list(1, 100).total()).isEqualTo(totalBeforeHttp + 2);

        mockMvc.perform(post("/api/book/batch-tx")
                        .contentType(MediaType.APPLICATION_JSON)
                        .content("""
                                {"first_title":"Http Rb 1","second_title":"Http Rb 2","author":"SeaORM","force_rollback":true}
                                """))
                .andExpect(status().isConflict())
                .andExpect(jsonPath("$.rolled_back").value(true));
        assertThat(bookClient.list(1, 100).total()).isEqualTo(totalBeforeHttp + 2);

        // 3. Java 内部直接调用由 #[flystem_ffi] 生成的强类型 BookClient.batchTx(...)
        BookClient.BatchTxResult committed = bookClient.batchTx(
                new BookClient.BatchTxRequest("Client Tx 1", "Client Tx 2", "SeaORM", false),
                principalUserId
        );
        assertThat(committed.committed()).isTrue();
        assertThat(committed.ids()).hasSize(2);
        assertThat(bookClient.list(1, 100).total()).isEqualTo(totalBeforeHttp + 4);

        BookClient.BatchTxResult rolledBack = bookClient.batchTx(
                new BookClient.BatchTxRequest("Client Rb 1", "Client Rb 2", "SeaORM", true),
                principalUserId
        );
        assertThat(rolledBack.committed()).isFalse();
        assertThat(rolledBack.rolledBack()).isTrue();
        assertThat(bookClient.list(1, 100).total()).isEqualTo(totalBeforeHttp + 4);

        for (UUID txId : committed.ids()) {
            bookClient.delete(txId, principalUserId);
        }

        // 4. 外层 Spring @Transactional 包含 Rust 内部 batchTx（Savepoint 嵌套语义）
        long booksBeforeNested = bookClient.count(Map.of());
        long ordersBeforeNested = borrowOrderJpaRepository.count();

        // 4a. Rust 子事务局部回滚，外层 Java JPA 订单正常提交
        UUID keptOrderId = bookHybridService.outerTransactionWithNestedRustBatchTx(
                "SavepointKeeper", principalUserId, true, false
        );
        assertThat(bookClient.count(Map.of())).isEqualTo(booksBeforeNested);
        assertThat(borrowOrderJpaRepository.findById(keptOrderId)).isPresent();
        assertThat(borrowOrderJpaRepository.count()).isEqualTo(ordersBeforeNested + 1);

        // 4b. Rust 子事务提交 Savepoint，但外层 Spring @Transactional 抛异常 -> 两者一并原子回滚
        assertThatThrownBy(() -> bookHybridService.outerTransactionWithNestedRustBatchTx(
                "OuterRollback", principalUserId, false, true
        )).isInstanceOf(IllegalStateException.class);
        assertThat(bookClient.count(Map.of())).isEqualTo(booksBeforeNested);
        assertThat(borrowOrderJpaRepository.count()).isEqualTo(ordersBeforeNested + 1);
    }

    @Test
    void twoIndependentPluginsShareSingleHostAxumAndTokioRuntimeWithAbiCheck() throws Exception {
        // 1. 全局仅启用 1 个共享宿主 dylib 与 1 个 Tokio Runtime
        assertThat(runtimeManager.isUsingSharedHost()).isTrue();
        assertThat(hostManager.hostAbiFingerprint()).contains("flystem-host=");
        assertThat(runtimeManager.rustActiveThreads()).isGreaterThanOrEqualTo(1L);

        // 2. 两个独立插件（flystem_catalog_ffi.dll 与 flystem_note_ffi.dll）均共享同一个已初始化的 Tokio Runtime
        mockMvc.perform(get("/api/rust/ping"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.module").value("flystem_catalog_ffi"))
                .andExpect(jsonPath("$.shared_tokio_active").value(true));

        mockMvc.perform(get("/api/reading_note/ping"))
                .andExpect(status().isOk())
                .andExpect(jsonPath("$.module").value("flystem_note_ffi"))
                .andExpect(jsonPath("$.shared_tokio_active").value(true));

        // 3. 验证 ABI 指纹不匹配时启动期 Fail-Fast 抛出 NativeAbiMismatchException
        String noteDll = hostManager.sharedNativeDir()
                .resolve(System.mapLibraryName("flystem_note_ffi"))
                .toAbsolutePath()
                .toString();
        assertThatThrownBy(() -> FlystemFfiHostManager.verifyPluginAbi(
                "flystem_note_ffi",
                noteDll,
                "flystem-host=0.1.0|rustc=1.99.0(fake)|target=x86_64-pc-windows-msvc|user_id=uuid|tenant_id=uuid"
        )).isInstanceOf(NativeAbiMismatchException.class)
                .hasMessageContaining("ABI fingerprint mismatch");
    }
}
