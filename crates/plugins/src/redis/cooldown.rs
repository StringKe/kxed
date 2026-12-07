//! 告警与事件冷却去重原语：基于 Redis 单键 `SET key 1 NX PX <ttl>`，支持 6h 级冷却窗口与无 Redis 环境的内存测试后端。

use crate::redis::script::{
    build_key, format_namespace_prefix, lock_ignoring_poison, normalize_prefix, ttl_px,
};
use crate::redis::{RedisError, RedisPool};
use fred::prelude::{Expiration, KeysInterface, SetOptions};
use kxed_core::crypto::AppConfig;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

const DEFAULT_SEGMENT: &str = "cooldown";
const DEFAULT_PREFIX: &str = "kxed:cooldown";
const MEMORY_PRUNE_THRESHOLD: usize = 1024;

#[derive(Clone)]
enum CooldownBackend {
    Redis(RedisPool),
    Memory(Arc<Mutex<HashMap<String, Instant>>>),
}

/// 告警、通知或事件的冷却窗口去重器：生产环境经 [`Self::new`] / [`Self::for_app`] 复用 [`RedisPool`]（原子 `SET key 1 NX PX`），
/// 无 Redis 环境的单元测试经 [`Self::in_memory`] 使用进程内内存后端。
#[derive(Clone)]
pub struct CooldownDeduper {
    backend: CooldownBackend,
    prefix: String,
}

impl fmt::Debug for CooldownDeduper {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let backend = match self.backend {
            CooldownBackend::Redis(_) => "redis",
            CooldownBackend::Memory(_) => "memory",
        };
        formatter
            .debug_struct("CooldownDeduper")
            .field("backend", &backend)
            .field("prefix", &self.prefix)
            .finish()
    }
}

impl CooldownDeduper {
    /// 基于共享 [`RedisPool`] 创建冷却去重器，默认键前缀为 `kxed:cooldown`。
    pub fn new(pool: RedisPool) -> Self {
        Self {
            backend: CooldownBackend::Redis(pool),
            prefix: DEFAULT_PREFIX.to_owned(),
        }
    }

    /// 按 [`AppConfig::redis_prefix`] 创建带应用命名空间隔离的 Redis 冷却去重器（`<slug>:cooldown` 或 `kxed:cooldown`）。
    pub fn for_app(pool: RedisPool, app: &AppConfig) -> Self {
        Self {
            backend: CooldownBackend::Redis(pool),
            prefix: app.redis_prefix(DEFAULT_SEGMENT),
        }
    }

    /// 创建进程内内存后端的冷却去重器，用于无 Redis 环境的单元测试。
    pub fn in_memory() -> Self {
        Self {
            backend: CooldownBackend::Memory(Arc::new(Mutex::new(HashMap::new()))),
            prefix: DEFAULT_PREFIX.to_owned(),
        }
    }

    /// 设置应用级命名空间（拼接为 `<namespace>:cooldown`），使共享 Redis 中的不同业务隔离键空间。
    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        self.prefix = format_namespace_prefix(&namespace.into(), DEFAULT_SEGMENT);
        self
    }

    /// 显式覆盖完整键前缀（自动去除尾部冒号），最终键名为 `<prefix>:<key>`。
    pub fn with_key_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = normalize_prefix(&prefix.into(), DEFAULT_PREFIX);
        self
    }

    /// 返回当前生效的键前缀（不含尾部冒号）。
    pub fn key_prefix(&self) -> &str {
        &self.prefix
    }

    /// 尝试进入冷却周期：首次或已过期时原子写入 TTL 并返回 `Ok(true)`，冷却期内返回 `Ok(false)`；
    /// `key` 为空或 `cooldown` 为零时返回 `Err(RedisError::Rejected)`。
    pub async fn try_acquire(&self, key: &str, cooldown: Duration) -> Result<bool, RedisError> {
        let full_key = build_key(&self.prefix, key)?;
        let px = ttl_px(cooldown)?;
        match &self.backend {
            CooldownBackend::Redis(pool) => {
                let reply: Option<String> = pool
                    .set(
                        full_key.as_str(),
                        "1",
                        Some(Expiration::PX(px)),
                        Some(SetOptions::NX),
                        false,
                    )
                    .await
                    .map_err(RedisError::from)?;
                Ok(reply.is_some())
            }
            CooldownBackend::Memory(entries) => {
                let now = Instant::now();
                let mut guard = lock_ignoring_poison(entries);
                if guard.len() >= MEMORY_PRUNE_THRESHOLD {
                    guard.retain(|_, deadline| *deadline > now);
                }
                if let Some(&deadline) = guard.get(&full_key) {
                    if deadline > now {
                        return Ok(false);
                    }
                }
                let deadline = now + Duration::from_millis(u64::try_from(px).unwrap_or(u64::MAX));
                guard.insert(full_key, deadline);
                Ok(true)
            }
        }
    }

    /// 查询 `key` 当前剩余冷却时间；不存在或已过期时返回 `Ok(None)`。
    pub async fn remaining(&self, key: &str) -> Result<Option<Duration>, RedisError> {
        let full_key = build_key(&self.prefix, key)?;
        match &self.backend {
            CooldownBackend::Redis(pool) => {
                let pttl: i64 = pool
                    .pttl(full_key.as_str())
                    .await
                    .map_err(RedisError::from)?;
                if pttl > 0 {
                    Ok(Some(Duration::from_millis(pttl as u64)))
                } else {
                    Ok(None)
                }
            }
            CooldownBackend::Memory(entries) => {
                let now = Instant::now();
                let mut guard = lock_ignoring_poison(entries);
                match guard.get(&full_key).copied() {
                    Some(deadline) if deadline > now => {
                        Ok(Some(deadline.saturating_duration_since(now)))
                    }
                    Some(_) => {
                        guard.remove(&full_key);
                        Ok(None)
                    }
                    None => Ok(None),
                }
            }
        }
    }

    /// 主动解除 `key` 的冷却状态，使下一次 [`try_acquire`](Self::try_acquire) 可立即通过。
    pub async fn clear(&self, key: &str) -> Result<(), RedisError> {
        let full_key = build_key(&self.prefix, key)?;
        match &self.backend {
            CooldownBackend::Redis(pool) => {
                let _: i64 = pool
                    .del(full_key.as_str())
                    .await
                    .map_err(RedisError::from)?;
                Ok(())
            }
            CooldownBackend::Memory(entries) => {
                lock_ignoring_poison(entries).remove(&full_key);
                Ok(())
            }
        }
    }
}
