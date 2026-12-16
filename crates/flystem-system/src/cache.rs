//! 轻量级进程内 TTL 缓存（供高频读、低频写的字典与动态系统配置使用，写操作自动失效）。

use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};

pub struct TtlCache<V: Clone> {
    ttl: Duration,
    entries: RwLock<HashMap<String, (Instant, V)>>,
}

impl<V: Clone> TtlCache<V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn get(&self, key: &str) -> Option<V> {
        let guard = self.entries.read().ok()?;
        let (exp, val) = guard.get(key)?;
        if Instant::now() < *exp {
            Some(val.clone())
        } else {
            None
        }
    }

    pub fn insert(&self, key: String, value: V) {
        if let Ok(mut guard) = self.entries.write() {
            let now = Instant::now();
            if guard.len() > 1024 {
                guard.retain(|_, (exp, _)| now < *exp);
            }
            guard.insert(key, (now + self.ttl, value));
        }
    }

    pub fn invalidate(&self, key: &str) {
        if let Ok(mut guard) = self.entries.write() {
            guard.remove(key);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.entries.write() {
            guard.clear();
        }
    }
}
