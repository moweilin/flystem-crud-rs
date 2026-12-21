package com.flystem.ffi.core;

import com.fasterxml.jackson.core.type.TypeReference;
import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.sun.jna.Callback;
import com.sun.jna.Library;
import com.sun.jna.Memory;
import com.sun.jna.Native;
import com.sun.jna.Platform;
import com.sun.jna.Pointer;

import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.sql.Connection;
import java.sql.Date;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.ResultSetMetaData;
import java.sql.SQLException;
import java.sql.Savepoint;
import java.sql.Statement;
import java.sql.Time;
import java.sql.Timestamp;
import java.sql.Types;
import java.time.Instant;
import java.time.LocalDate;
import java.time.LocalDateTime;
import java.time.LocalTime;
import java.time.OffsetDateTime;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Deque;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;

/**
 * 框架无关的 Java 21 JNA 桥接核心：
 * <ul>
 *   <li>通道 A：同线程同步调用 {@code flystem_crud_call}，并通过 {@link ConnectionProvider} 回调 JDBC（天然复用事务）；</li>
 *   <li>通道 B：暴露 {@code flystem_rt_init} / {@code flystem_rt_active_threads} / {@code flystem_rt_shutdown} 托管 Tokio 生命周期；</li>
 *   <li>用户权限上下文：每次调用自动经 {@link FlystemFfiUserProvider} 拉取 {@link FfiAuthContext} 装入请求信封透传给 Rust。</li>
 * </ul>
 */
public final class FlystemFfiBridge {

    public interface SqlCallback extends Callback {
        Pointer invoke(Pointer ctx, Pointer reqJson);
    }

    public interface ThreadCountCallback extends Callback {
        void invoke(Pointer ctx, long activeThreads);
    }

    public interface NativeCrudLib extends Library {
        Pointer flystem_crud_call(
                String backend,
                String reqJson,
                SqlCallback sqlCb,
                Pointer freeCb,
                Pointer ctx
        );

        Pointer flystem_http_call(
                String backend,
                String reqJson,
                SqlCallback sqlCb,
                Pointer freeCb,
                Pointer ctx
        );

        void flystem_crud_free(Pointer ptr);

        int flystem_rt_init(
                int workerThreads,
                int maxBlockingThreads,
                long keepAliveSecs,
                ThreadCountCallback threadCountCb,
                Pointer ctx
        );

        long flystem_rt_active_threads();

        void flystem_rt_shutdown(long timeoutMs);
    }

    private final NativeCrudLib lib;
    private final String backend;
    private final ConnectionProvider connectionProvider;
    private final ObjectMapper objectMapper;
    private final FlystemFfiUserProvider userProvider;

    public FlystemFfiBridge(
            Path libraryPath,
            String backend,
            ConnectionProvider connectionProvider,
            ObjectMapper objectMapper
    ) {
        this(libraryPath, backend, connectionProvider, objectMapper, FlystemFfiUserProvider.anonymous());
    }

    public FlystemFfiBridge(
            Path libraryPath,
            String backend,
            ConnectionProvider connectionProvider,
            ObjectMapper objectMapper,
            FlystemFfiUserProvider userProvider
    ) {
        this(
                Objects.requireNonNull(libraryPath, "libraryPath must not be null").toAbsolutePath().toString(),
                backend,
                connectionProvider,
                objectMapper,
                userProvider
        );
    }

    /**
     * 按逻辑库名加载原生共享库：
     * 优先从 JAR 类路径 {@code META-INF/native/<jna-platform>/<mapped-lib>} 提取加载
     *（如 {@code META-INF/native/win32-x86-64/flystem_book_ffi.dll}、
     * {@code META-INF/native/linux-x86-64/libflystem_book_ffi.so}），
     * 未命中时回退至 JNA 默认查找（根目录与系统库路径）。
     */
    public static FlystemFfiBridge fromLibraryName(
            String libraryName,
            String backend,
            ConnectionProvider connectionProvider,
            ObjectMapper objectMapper,
            FlystemFfiUserProvider userProvider
    ) {
        Objects.requireNonNull(libraryName, "libraryName must not be null");
        String trimmed = libraryName.trim();
        String loadTarget = extractBundledNativeIfPresent(trimmed);
        return new FlystemFfiBridge(loadTarget, backend, connectionProvider, objectMapper, userProvider);
    }

    /**
     * 经由 {@link FlystemFfiHostManager} 加载共享 {@code dylib} 宿主模式下的独立插件库：
     * 自动解压至与 {@code flystem_native_host} 同一进程私有目录，并在加载期强校验 ABI 指纹一致。
     */
    public static FlystemFfiBridge fromHostManager(
            String moduleName,
            String libraryName,
            FlystemFfiHostManager hostManager,
            String backend,
            ConnectionProvider connectionProvider,
            ObjectMapper objectMapper,
            FlystemFfiUserProvider userProvider
    ) {
        Objects.requireNonNull(hostManager, "hostManager must not be null");
        String loadTarget = hostManager.resolveAndVerifyPlugin(moduleName, libraryName);
        return new FlystemFfiBridge(loadTarget, backend, connectionProvider, objectMapper, userProvider);
    }

    private static String extractBundledNativeIfPresent(String libraryName) {
        String mappedFile = System.mapLibraryName(libraryName);
        String resourcePath = "/META-INF/native/" + Platform.RESOURCE_PREFIX + "/" + mappedFile;
        try (InputStream in = FlystemFfiBridge.class.getResourceAsStream(resourcePath)) {
            if (in == null) {
                return libraryName;
            }
            Path tempDir = Files.createTempDirectory("flystem-native-");
            Path extracted = tempDir.resolve(mappedFile);
            Files.copy(in, extracted, StandardCopyOption.REPLACE_EXISTING);
            extracted.toFile().deleteOnExit();
            tempDir.toFile().deleteOnExit();
            return extracted.toAbsolutePath().toString();
        } catch (IOException e) {
            throw new IllegalStateException("Failed to extract bundled native library: " + resourcePath, e);
        }
    }

    private FlystemFfiBridge(
            String loadTarget,
            String backend,
            ConnectionProvider connectionProvider,
            ObjectMapper objectMapper,
            FlystemFfiUserProvider userProvider
    ) {
        Objects.requireNonNull(connectionProvider, "connectionProvider must not be null");
        this.lib = Native.load(loadTarget, NativeCrudLib.class);
        this.backend = backend == null || backend.isBlank() ? "postgres" : backend;
        this.connectionProvider = connectionProvider;
        this.objectMapper = objectMapper == null ? new ObjectMapper() : objectMapper;
        this.userProvider = userProvider == null ? FlystemFfiUserProvider.anonymous() : userProvider;
    }

    public NativeCrudLib nativeLib() {
        return lib;
    }

    public <T> T convert(JsonNode node, Class<T> targetType) {
        return objectMapper.convertValue(node, targetType);
    }

    public <T> T convert(JsonNode node, TypeReference<T> typeRef) {
        return objectMapper.convertValue(node, typeRef);
    }

    /**
     * 使用当前 {@link FlystemFfiUserProvider} 自动提取的用户上下文执行 FFI 调用。
     * {@code actorId} 支持 {@link UUID}、{@link Long}、{@link String} 或 {@code null}（为 {@code null} 时自动回退至 {@code auth.userId}）。
     */
    public JsonNode call(String entity, String action, Object actorId, Object payload) {
        FfiAuthContext auth = userProvider.currentUser();
        return callWithAuth(entity, action, actorId, auth, payload);
    }

    /**
     * 显式指定 {@link FfiAuthContext} 执行 FFI 调用（如系统启动期元数据发现或测试场景）。
     */
    public JsonNode callWithAuth(
            String entity,
            String action,
            Object actorId,
            FfiAuthContext auth,
            Object payload
    ) {
        List<Memory> callBuffers = new ArrayList<>();
        SqlSessionState txState = new SqlSessionState();
        try {
            Map<String, Object> envelope = new LinkedHashMap<>();
            envelope.put("entity", entity);
            envelope.put("action", action);
            if (actorId != null) {
                envelope.put("actor_id", actorId instanceof Number ? actorId : actorId.toString());
            } else if (auth != null && auth.userId() != null && !auth.userId().isBlank()) {
                envelope.put("actor_id", auth.userId());
            }
            if (auth != null) {
                envelope.put("auth", auth);
            }
            envelope.put("payload", payload == null ? Map.of() : payload);

            String reqJson = objectMapper.writeValueAsString(envelope);
            SqlCallback sqlCb = (ctx, reqPtr) -> handleSqlCallback(reqPtr, callBuffers, txState);

            Pointer rawResp = lib.flystem_crud_call(backend, reqJson, sqlCb, Pointer.NULL, Pointer.NULL);
            if (rawResp == null || Pointer.nativeValue(rawResp) == 0L) {
                throw new NativeCrudException("FFI_NULL", "flystem_crud_call returned null");
            }

            String respJson;
            try {
                respJson = rawResp.getString(0, StandardCharsets.UTF_8.name());
            } finally {
                lib.flystem_crud_free(rawResp);
            }

            JsonNode root = objectMapper.readTree(respJson);
            if (!root.path("ok").asBoolean(false)) {
                throw new NativeCrudException(
                        root.path("code").asText("INTERNAL"),
                        root.path("message").asText("unknown native error")
                );
            }
            return root.path("data");
        } catch (NativeCrudException e) {
            throw e;
        } catch (Exception e) {
            throw new NativeCrudException("FFI_ERROR", e.getMessage() == null ? e.toString() : e.getMessage());
        } finally {
            txState.cleanupRollbackIfOpen(connectionProvider);
            callBuffers.clear();
        }
    }

    /**
     * 进程内 Axum Router-over-FFI 调用：将原始 HTTP 请求直接转发给 Rust {@code flystem_http_call}，
     * 自动附带 {@link FlystemFfiUserProvider#currentUser()}，事务由 Rust SeaORM 自行管理。
     */
    public HttpFfiResponse httpCall(
            String method,
            String uri,
            List<List<String>> headers,
            byte[] body
    ) {
        return httpCallWithAuth(method, uri, headers, body, userProvider.currentUser());
    }

    public HttpFfiResponse httpCallWithAuth(
            String method,
            String uri,
            List<List<String>> headers,
            byte[] body,
            FfiAuthContext auth
    ) {
        List<Memory> callBuffers = new ArrayList<>();
        SqlSessionState txState = new SqlSessionState();
        try {
            Map<String, Object> envelope = new LinkedHashMap<>();
            envelope.put("method", method);
            envelope.put("uri", uri);
            envelope.put("headers", headers == null ? List.of() : headers);
            if (body != null && body.length > 0) {
                envelope.put("body_base64", Base64.getEncoder().encodeToString(body));
            }
            if (auth != null) {
                envelope.put("auth", auth);
            }

            String reqJson = objectMapper.writeValueAsString(envelope);
            SqlCallback sqlCb = (ctx, reqPtr) -> handleSqlCallback(reqPtr, callBuffers, txState);

            Pointer rawResp = lib.flystem_http_call(backend, reqJson, sqlCb, Pointer.NULL, Pointer.NULL);
            if (rawResp == null || Pointer.nativeValue(rawResp) == 0L) {
                throw new NativeCrudException("FFI_NULL", "flystem_http_call returned null");
            }

            String respJson;
            try {
                respJson = rawResp.getString(0, StandardCharsets.UTF_8.name());
            } finally {
                lib.flystem_crud_free(rawResp);
            }

            JsonNode root = objectMapper.readTree(respJson);
            int status = root.path("status").asInt(500);
            List<List<String>> respHeaders = new ArrayList<>();
            JsonNode hdrNode = root.path("headers");
            if (hdrNode.isArray()) {
                for (JsonNode pair : hdrNode) {
                    if (pair.isArray() && pair.size() >= 2) {
                        respHeaders.add(List.of(pair.get(0).asText(""), pair.get(1).asText("")));
                    }
                }
            }
            String b64 = root.path("body_base64").asText("");
            byte[] respBody = b64.isEmpty() ? new byte[0] : Base64.getDecoder().decode(b64);
            return new HttpFfiResponse(status, respHeaders, respBody);
        } catch (NativeCrudException e) {
            throw e;
        } catch (Exception e) {
            throw new NativeCrudException("FFI_HTTP_ERROR", e.getMessage() == null ? e.toString() : e.getMessage());
        } finally {
            txState.cleanupRollbackIfOpen(connectionProvider);
            callBuffers.clear();
        }
    }

    /**
     * 查询 Rust cdylib 暴露的全部实体元信息（用于启动期动态路由发现）。
     */
    public JsonNode discoverMeta() {
        return callWithAuth("*", "meta", null, FfiAuthContext.anonymous(), Map.of());
    }

    /**
     * 触发 Rust 侧 Entity-First 幂等建表（{@code CREATE TABLE IF NOT EXISTS}），
     * 经由当前 {@link ConnectionProvider}（JDBC）直接在宿主库上创建 Rust 领域表，
     * 无需在 Java 侧手写重复的 JPA {@code @Entity}。
     */
    public JsonNode syncSchema() {
        return callWithAuth("*", "sync_schema", null, FfiAuthContext.anonymous(), Map.of());
    }

    /**
     * 单次 FFI 调用期间的 SeaORM 本地事务与嵌套 Savepoint 状态：
     * <ul>
     *   <li>无外层事务时：由 SeaORM 经 {@code begin/commit/rollback} 固定 JDBC 连接并自主控制提交/回滚；</li>
     *   <li>存在外层 Spring {@code @Transactional}（或 SeaORM 嵌套子事务）时：自动降级为 JDBC {@link Savepoint}，
     *       等价于 {@code PROPAGATION_NESTED}（Rust 内部可独立局部回滚，同时外层回滚时一并原子撤回）。</li>
     * </ul>
     */
    private static final class SqlSessionState {
        Connection pinnedTxConn;
        boolean originalAutoCommit = true;
        final Deque<Savepoint> savepoints = new ArrayDeque<>();

        void cleanupRollbackIfOpen(ConnectionProvider provider) {
            while (!savepoints.isEmpty()) {
                Savepoint sp = savepoints.pop();
                if (pinnedTxConn != null) {
                    try {
                        pinnedTxConn.rollback(sp);
                    } catch (SQLException ignored) {
                    }
                } else {
                    Connection ext = null;
                    try {
                        ext = provider.acquire();
                        ext.rollback(sp);
                    } catch (SQLException ignored) {
                    } finally {
                        if (ext != null) {
                            provider.release(ext);
                        }
                    }
                }
            }
            if (pinnedTxConn != null) {
                Connection c = pinnedTxConn;
                pinnedTxConn = null;
                try {
                    c.rollback();
                } catch (SQLException ignored) {
                }
                try {
                    c.setAutoCommit(originalAutoCommit);
                } catch (SQLException ignored) {
                }
                provider.release(c);
            }
        }
    }

    private Pointer handleSqlCallback(Pointer reqPtr, List<Memory> callBuffers, SqlSessionState txState) {
        Map<String, Object> resp = new LinkedHashMap<>();
        Connection conn = null;
        boolean borrowedForThisOp = false;
        try {
            String reqJson = reqPtr.getString(0, StandardCharsets.UTF_8.name());
            JsonNode req = objectMapper.readTree(reqJson);
            String op = req.path("op").asText();
            String sql = req.path("sql").asText("");
            List<JsonNode> values = new ArrayList<>();
            if (req.has("values") && req.get("values").isArray()) {
                req.get("values").forEach(values::add);
            }

            switch (op) {
                case "begin" -> {
                    if (txState.pinnedTxConn != null) {
                        // SeaORM 嵌套子事务：在已固定连接上创建 JDBC Savepoint
                        txState.savepoints.push(txState.pinnedTxConn.setSavepoint());
                    } else {
                        Connection candidate = connectionProvider.acquire();
                        if (connectionProvider.isExternallyTransactional(candidate)) {
                            // 已处于 Spring @Transactional 中：创建 JDBC Savepoint（PROPAGATION_NESTED）
                            try {
                                txState.savepoints.push(candidate.setSavepoint());
                            } finally {
                                connectionProvider.release(candidate);
                            }
                        } else {
                            // 无外部事务：由 SeaORM 自主开启 JDBC 事务并固定当前连接
                            txState.originalAutoCommit = candidate.getAutoCommit();
                            candidate.setAutoCommit(false);
                            txState.pinnedTxConn = candidate;
                        }
                    }
                    resp.put("ok", true);
                }
                case "commit" -> {
                    if (!txState.savepoints.isEmpty()) {
                        Savepoint sp = txState.savepoints.pop();
                        if (txState.pinnedTxConn != null) {
                            releaseSavepointQuietly(txState.pinnedTxConn, sp);
                        } else {
                            Connection ext = connectionProvider.acquire();
                            try {
                                releaseSavepointQuietly(ext, sp);
                            } finally {
                                connectionProvider.release(ext);
                            }
                        }
                    } else if (txState.pinnedTxConn != null) {
                        Connection c = txState.pinnedTxConn;
                        txState.pinnedTxConn = null;
                        try {
                            c.commit();
                        } finally {
                            try {
                                c.setAutoCommit(txState.originalAutoCommit);
                            } catch (SQLException ignored) {
                            }
                            connectionProvider.release(c);
                        }
                    }
                    resp.put("ok", true);
                }
                case "rollback" -> {
                    if (!txState.savepoints.isEmpty()) {
                        Savepoint sp = txState.savepoints.pop();
                        if (txState.pinnedTxConn != null) {
                            txState.pinnedTxConn.rollback(sp);
                        } else {
                            Connection ext = connectionProvider.acquire();
                            try {
                                ext.rollback(sp);
                            } finally {
                                connectionProvider.release(ext);
                            }
                        }
                    } else if (txState.pinnedTxConn != null) {
                        Connection c = txState.pinnedTxConn;
                        txState.pinnedTxConn = null;
                        try {
                            c.rollback();
                        } finally {
                            try {
                                c.setAutoCommit(txState.originalAutoCommit);
                            } catch (SQLException ignored) {
                            }
                            connectionProvider.release(c);
                        }
                    }
                    resp.put("ok", true);
                }
                case "ping" -> {
                    if (txState.pinnedTxConn != null) {
                        conn = txState.pinnedTxConn;
                    } else {
                        conn = connectionProvider.acquire();
                        borrowedForThisOp = true;
                    }
                    resp.put("ok", conn.isValid(5));
                }
                case "query" -> {
                    if (txState.pinnedTxConn != null) {
                        conn = txState.pinnedTxConn;
                    } else {
                        conn = connectionProvider.acquire();
                        borrowedForThisOp = true;
                    }
                    try (PreparedStatement ps = conn.prepareStatement(sql)) {
                        bindValues(ps, values);
                        try (ResultSet rs = ps.executeQuery()) {
                            resp.put("ok", true);
                            resp.put("rows", readRows(rs));
                        }
                    }
                }
                case "execute" -> {
                    if (txState.pinnedTxConn != null) {
                        conn = txState.pinnedTxConn;
                    } else {
                        conn = connectionProvider.acquire();
                        borrowedForThisOp = true;
                    }
                    try (PreparedStatement ps = conn.prepareStatement(sql, Statement.RETURN_GENERATED_KEYS)) {
                        bindValues(ps, values);
                        int affected = ps.executeUpdate();
                        long lastId = 0L;
                        try (ResultSet keys = ps.getGeneratedKeys()) {
                            if (keys.next()) {
                                Object keyObj = keys.getObject(1);
                                if (keyObj instanceof Number num) {
                                    lastId = num.longValue();
                                }
                            }
                        } catch (SQLException ignored) {
                            // 非自增主键表（如 UUID）无数值 generated keys
                        }
                        resp.put("ok", true);
                        resp.put("rows_affected", affected);
                        resp.put("last_insert_id", lastId);
                    }
                }
                default -> {
                    resp.put("ok", false);
                    resp.put("error", "unsupported proxy op: " + op);
                }
            }
        } catch (Exception e) {
            resp.put("ok", false);
            resp.put("error", e.getMessage() == null ? e.toString() : e.getMessage());
        } finally {
            if (borrowedForThisOp && conn != null) {
                connectionProvider.release(conn);
            }
        }

        try {
            byte[] utf8 = objectMapper.writeValueAsString(resp).getBytes(StandardCharsets.UTF_8);
            Memory mem = new Memory(utf8.length + 1L);
            mem.write(0, utf8, 0, utf8.length);
            mem.setByte(utf8.length, (byte) 0);
            callBuffers.add(mem);
            return mem;
        } catch (Exception e) {
            throw new RuntimeException("failed to encode SqlProxyResponse", e);
        }
    }

    private static void bindValues(PreparedStatement ps, List<JsonNode> values) throws SQLException {
        for (int i = 0; i < values.size(); i++) {
            int idx = i + 1;
            JsonNode tv = values.get(i);
            String type = tv.path("type").asText("null");
            JsonNode v = tv.get("value");
            switch (type) {
                case "null" -> ps.setNull(idx, Types.NULL);
                case "bool" -> ps.setBoolean(idx, v.asBoolean());
                case "i32" -> ps.setInt(idx, v.asInt());
                case "i64", "u64" -> ps.setLong(idx, v.asLong());
                case "f64" -> ps.setDouble(idx, v.asDouble());
                case "string" -> ps.setString(idx, v.asText());
                case "bytes" -> ps.setBytes(idx, Base64.getDecoder().decode(v.asText()));
                case "uuid" -> ps.setObject(idx, UUID.fromString(v.asText()));
                case "date_time_utc" -> ps.setTimestamp(idx, Timestamp.from(Instant.parse(v.asText())));
                case "date_time_naive" -> ps.setTimestamp(idx, Timestamp.valueOf(LocalDateTime.parse(v.asText())));
                case "date" -> ps.setDate(idx, Date.valueOf(LocalDate.parse(v.asText())));
                case "time" -> ps.setTime(idx, Time.valueOf(LocalTime.parse(v.asText())));
                case "json" -> ps.setString(idx, v.toString());
                default -> ps.setObject(idx, v == null ? null : v.asText());
            }
        }
    }

    private static List<Map<String, Object>> readRows(ResultSet rs) throws SQLException {
        ResultSetMetaData meta = rs.getMetaData();
        int cols = meta.getColumnCount();
        List<Map<String, Object>> rows = new ArrayList<>();
        while (rs.next()) {
            Map<String, Object> row = new LinkedHashMap<>();
            for (int c = 1; c <= cols; c++) {
                String label = meta.getColumnLabel(c);
                int sqlType = meta.getColumnType(c);
                Object val = rs.getObject(c);
                row.put(label, toTypedValue(val, sqlType));
            }
            rows.add(row);
        }
        return rows;
    }

    private static Map<String, Object> toTypedValue(Object val, int sqlType) {
        if (val == null) {
            return Map.of("type", "null");
        }
        if (val instanceof Boolean b) {
            return Map.of("type", "bool", "value", b);
        }
        if (val instanceof Integer || val instanceof Short || val instanceof Byte) {
            return Map.of("type", "i32", "value", ((Number) val).intValue());
        }
        if (val instanceof Long l) {
            return Map.of("type", "i64", "value", l);
        }
        if (val instanceof Number n) {
            return Map.of("type", "f64", "value", n.doubleValue());
        }
        if (val instanceof UUID u) {
            return Map.of("type", "uuid", "value", u.toString());
        }
        if (val instanceof byte[] bytes) {
            if (sqlType == Types.BINARY && bytes.length == 16) {
                ByteBuffer bb = ByteBuffer.wrap(bytes);
                UUID u = new UUID(bb.getLong(), bb.getLong());
                return Map.of("type", "uuid", "value", u.toString());
            }
            return Map.of("type", "bytes", "value", Base64.getEncoder().encodeToString(bytes));
        }
        if (val instanceof OffsetDateTime odt) {
            return Map.of("type", "date_time_utc", "value", odt.toInstant().toString());
        }
        if (val instanceof Instant inst) {
            return Map.of("type", "date_time_utc", "value", inst.toString());
        }
        if (val instanceof Timestamp ts) {
            return Map.of("type", "date_time_utc", "value", ts.toInstant().toString());
        }
        if (val instanceof Date d) {
            return Map.of("type", "date", "value", d.toLocalDate().toString());
        }
        if (val instanceof Time t) {
            return Map.of("type", "time", "value", t.toLocalTime().toString());
        }
        if (sqlType == Types.BINARY || sqlType == Types.VARBINARY) {
            return Map.of("type", "string", "value", val.toString());
        }
        return Map.of("type", "string", "value", val.toString());
    }

    private static void releaseSavepointQuietly(Connection conn, Savepoint sp) {
        try {
            conn.releaseSavepoint(sp);
        } catch (SQLException ignored) {
            // 部分驱动（如 Oracle/部分 H2 模式）不支持显式释放 Savepoint，随外层事务自动清理
        }
    }
}
