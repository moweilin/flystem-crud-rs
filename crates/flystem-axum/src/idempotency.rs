//! 基于 `Idempotency-Key`（或 `X-Idempotency-Key`）请求头的防重复提交中间件。
//!
//! 工作机制：
//! 1. 仅对携带 `Idempotency-Key` 的非幂等写请求（`POST` / `PUT` / `PATCH` / `DELETE`）生效；
//!    未携带该请求头时直接放行，对既有客户端零破坏。
//! 2. 相同 `(调用方标识, Method, Path, Idempotency-Key)` 正在处理中 → 立即返回 `409 Conflict`。
//! 3. 已处理完成（且状态码 `< 500`）→ 直接重放缓存响应并附加 `X-Idempotent-Replayed: true`，绝不重复执行业务逻辑。
//! 4. 若服务端返回 `5xx` 瞬时错误 → 自动释放该 Key，允许客户端安全重试。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use bytes::Bytes;

pub static HEADER_IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
pub static HEADER_X_IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("x-idempotency-key");
pub static HEADER_IDEMPOTENT_REPLAYED: HeaderName =
    HeaderName::from_static("x-idempotent-replayed");

#[derive(Clone)]
enum EntryState {
    InFlight,
    Completed {
        status: StatusCode,
        content_type: Option<HeaderValue>,
        body: Bytes,
    },
}

/// 进程内防重复提交存储（带 TTL 自动过期清理）。
#[derive(Clone)]
pub struct IdempotencyStore {
    ttl: Duration,
    max_body_bytes: usize,
    entries: Arc<Mutex<HashMap<String, (Instant, EntryState)>>>,
}

impl IdempotencyStore {
    /// 创建防重复提交存储（`ttl_secs` 为结果缓存与去重窗口，默认建议 300s）。
    pub fn new(ttl_secs: u64) -> Self {
        Self {
            ttl: Duration::from_secs(ttl_secs.max(10)),
            max_body_bytes: 2 * 1024 * 1024, // 最多缓存 2 MiB 响应体
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn begin(&self, composite_key: &str) -> Result<(), EntryState> {
        let now = Instant::now();
        let Ok(mut map) = self.entries.lock() else {
            return Ok(());
        };
        if map.len() > 4096 {
            map.retain(|_, (exp, _)| now < *exp);
        }
        if let Some((exp, state)) = map.get(composite_key) {
            if now < *exp {
                return Err(state.clone());
            }
        }
        map.insert(
            composite_key.to_string(),
            (now + self.ttl, EntryState::InFlight),
        );
        Ok(())
    }

    fn complete(
        &self,
        composite_key: &str,
        status: StatusCode,
        content_type: Option<HeaderValue>,
        body: Bytes,
    ) {
        let Ok(mut map) = self.entries.lock() else {
            return;
        };
        map.insert(
            composite_key.to_string(),
            (
                Instant::now() + self.ttl,
                EntryState::Completed {
                    status,
                    content_type,
                    body,
                },
            ),
        );
    }

    fn release(&self, composite_key: &str) {
        if let Ok(mut map) = self.entries.lock() {
            map.remove(composite_key);
        }
    }
}

fn extract_idempotency_key(req: &Request) -> Option<String> {
    req.headers()
        .get(&HEADER_IDEMPOTENCY_KEY)
        .or_else(|| req.headers().get(&HEADER_X_IDEMPOTENCY_KEY))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map(str::to_string)
}

fn caller_scope(req: &Request) -> String {
    if let Some(auth) = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        // 只取令牌末 16 字符作隔离作用域，不存完整令牌
        let suffix: String = auth
            .chars()
            .rev()
            .take(16)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return format!("auth:{suffix}");
    }
    let ip = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .unwrap_or("anon");
    format!("ip:{ip}")
}

/// Axum 防重复提交中间件。
pub async fn idempotency_middleware(
    State(store): State<IdempotencyStore>,
    req: Request,
    next: Next,
) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    let Some(idem_key) = extract_idempotency_key(&req) else {
        return next.run(req).await;
    };

    let composite_key = format!(
        "{}|{}|{}|{}",
        caller_scope(&req),
        req.method().as_str(),
        req.uri().path(),
        idem_key
    );

    match store.begin(&composite_key) {
        Ok(()) => {}
        Err(EntryState::InFlight) => {
            return (
                StatusCode::CONFLICT,
                Json(serde_json::json!({ "error": "相同请求正在处理中，请勿重复提交" })),
            )
                .into_response();
        }
        Err(EntryState::Completed {
            status,
            content_type,
            body,
        }) => {
            let mut resp = Response::builder()
                .status(status)
                .body(Body::from(body))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
            if let Some(ct) = content_type {
                resp.headers_mut().insert(header::CONTENT_TYPE, ct);
            }
            resp.headers_mut().insert(
                HEADER_IDEMPOTENT_REPLAYED.clone(),
                HeaderValue::from_static("true"),
            );
            return resp;
        }
    }

    let resp = next.run(req).await;
    let status = resp.status();
    if status.is_server_error() {
        store.release(&composite_key);
        return resp;
    }

    let content_type = resp.headers().get(header::CONTENT_TYPE).cloned();
    let (parts, body) = resp.into_parts();
    match to_bytes(body, store.max_body_bytes).await {
        Ok(bytes) => {
            store.complete(&composite_key, status, content_type, bytes.clone());
            Response::from_parts(parts, Body::from(bytes))
        }
        Err(_) => {
            store.release(&composite_key);
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idempotency_store_blocks_in_flight_and_replays_completed() {
        let store = IdempotencyStore::new(60);
        assert!(store.begin("k1").is_ok());
        assert!(matches!(store.begin("k1"), Err(EntryState::InFlight)));

        store.complete(
            "k1",
            StatusCode::CREATED,
            Some(HeaderValue::from_static("application/json")),
            Bytes::from_static(b"{\"id\":1}"),
        );
        match store.begin("k1") {
            Err(EntryState::Completed { status, body, .. }) => {
                assert_eq!(status, StatusCode::CREATED);
                assert_eq!(body.as_ref(), b"{\"id\":1}");
            }
            _ => panic!("expected completed replay"),
        }

        store.release("k1");
        assert!(store.begin("k1").is_ok());
    }
}
