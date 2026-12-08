//! Redis 分布式租约锁原语：基于 `SET key <token> NX PX <ttl>` 与单键 Lua 原子校验续期/释放，保护 Outbox / Cron 等多副本不重复投递。

use crate::redis::script::{
    acquire_redis_lock, build_key, format_namespace_prefix, generate_lock_token, memory_deadline,
    normalize_prefix, release_redis_lock, ttl_px, EXTEND_LOCK_SCRIPT,
};
use crate::redis::{RedisError, RedisPool};
use crate::sync::lock_ignoring_poison;
use kxed_core::crypto::AppConfig;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

const DEFAULT_SEGMENT: &str = "lock";
const DEFAULT_PREFIX: &str = "kxed:lock";
const MEMORY_PRUNE_THRESHOLD: usize = 1024;

#[derive(Clone)]
struct MemoryEntry {
    token: String,
    deadline: Instant,
}

#[derive(Clone)]
enum LockBackend {
    Redis(RedisPool),
    Memory(Arc<Mutex<HashMap<String, MemoryEntry>>>),
}

/// 基于 Redis 单键租约的分布式互斥锁工厂，100% 兼容 Redis Cluster（零 `CROSSSLOT` 风险）；
/// 无 Redis 环境的单元测试可通过 [`Self::in_memory`] 使用等价语义的进程内内存后端。
#[derive(Clone)]
pub struct DistributedLock {
    backend: LockBackend,
    prefix: String,
}

impl fmt::Debug for DistributedLock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let backend = match self.backend {
            LockBackend::Redis(_) => "redis",
            LockBackend::Memory(_) => "memory",
        };
        formatter
            .debug_struct("DistributedLock")
            .field("backend", &backend)
            .field("prefix", &self.prefix)
            .finish()
    }
}

/// [`DistributedLock::try_acquire`] 返回的租约句柄，持有 128 位安全随机令牌；
/// [`extend`](Self::extend) 与 [`release`](Self::release) 均经单键 Lua 原子校验令牌，未释放即丢弃时按令牌尽力释放。
#[must_use = "the lock lease is held until `release` is called or its ttl expires"]
pub struct LockLease {
    backend: LockBackend,
    full_key: String,
    logical_key: String,
    token: String,
    released: bool,
}

impl fmt::Debug for LockLease {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LockLease")
            .field("key", &self.logical_key)
            .field("released", &self.released)
            .finish()
    }
}

impl DistributedLock {
    /// 基于共享 [`RedisPool`] 创建分布式锁，默认键前缀为 `kxed:lock`。
    pub fn new(pool: RedisPool) -> Self {
        Self {
            backend: LockBackend::Redis(pool),
            prefix: DEFAULT_PREFIX.to_owned(),
        }
    }

    /// 按 [`AppConfig::redis_prefix`] 创建带应用命名空间隔离的分布式锁（`<slug>:lock` 或 `kxed:lock`）。
    pub fn for_app(pool: RedisPool, app: &AppConfig) -> Self {
        Self {
            backend: LockBackend::Redis(pool),
            prefix: app.redis_prefix(DEFAULT_SEGMENT),
        }
    }

    /// 创建进程内内存后端的分布式锁，用于无 Redis 环境的单元测试。
    pub fn in_memory() -> Self {
        Self {
            backend: LockBackend::Memory(Arc::new(Mutex::new(HashMap::new()))),
            prefix: DEFAULT_PREFIX.to_owned(),
        }
    }

    /// 设置应用级命名空间（拼接为 `<namespace>:lock`），使共享 Redis 中的不同业务隔离键空间。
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

    /// 非阻塞尝试获取租约：键空闲时写入安全随机令牌并设 `ttl` 返回 `Ok(Some)`，已被持有返回 `Ok(None)`；
    /// `key` 为空或 `ttl` 为零时返回 `Err(RedisError::Rejected)`。
    pub async fn try_acquire(
        &self,
        key: &str,
        ttl: Duration,
    ) -> Result<Option<LockLease>, RedisError> {
        let full_key = build_key(&self.prefix, key)?;
        let px = ttl_px(ttl)?;
        let token = generate_lock_token()?;
        let acquired = match &self.backend {
            LockBackend::Redis(pool) => acquire_redis_lock(pool, &full_key, &token, px).await?,
            LockBackend::Memory(entries) => acquire_memory(entries, &full_key, &token, px)?,
        };
        Ok(acquired.then(|| LockLease {
            backend: self.backend.clone(),
            full_key,
            logical_key: key.to_owned(),
            token,
            released: false,
        }))
    }

    /// 在分布式锁保护下执行 `future`：未抢到锁时跳过执行返回 `Ok(None)`，
    /// 抢到锁时执行并在完成后按令牌自动安全释放，返回 `Ok(Some(output))`。
    pub async fn with_lock<F, T>(
        &self,
        key: &str,
        ttl: Duration,
        future: F,
    ) -> Result<Option<T>, RedisError>
    where
        F: Future<Output = T>,
    {
        let Some(lease) = self.try_acquire(key, ttl).await? else {
            return Ok(None);
        };
        let output = future.await;
        match lease.release().await {
            Ok(true) => {}
            Ok(false) => tracing::warn!(
                key = key,
                "redis: distributed lock lease expired before the guarded future finished"
            ),
            Err(error) => tracing::warn!(
                key = key,
                %error,
                "redis: failed to release distributed lock lease; it will expire after ttl"
            ),
        }
        Ok(Some(output))
    }
}

impl LockLease {
    /// 返回加锁时传入的逻辑键名（不含命名空间前缀）。
    pub fn key(&self) -> &str {
        &self.logical_key
    }

    /// 返回本租约持有的随机唯一令牌。
    pub fn token(&self) -> &str {
        &self.token
    }

    /// 仅当锁仍归当前租约持有（令牌匹配且未过期）时原子延长过期时间至 `ttl` 并返回 `Ok(true)`；
    /// 已过期、已释放或已被他人接管时返回 `Ok(false)`，绝不误续他人锁。
    pub async fn extend(&self, ttl: Duration) -> Result<bool, RedisError> {
        let px = ttl_px(ttl)?;
        if self.released {
            return Ok(false);
        }
        match &self.backend {
            LockBackend::Redis(pool) => {
                let args = vec![self.token.clone(), px.to_string()];
                EXTEND_LOCK_SCRIPT
                    .run(pool, self.full_key.clone(), args)
                    .await
                    .map(|extended| extended == 1)
                    .map_err(RedisError::from)
            }
            LockBackend::Memory(entries) => {
                let now = Instant::now();
                let deadline = memory_deadline(now, px)?;
                let mut guard = lock_ignoring_poison(entries);
                let Some(entry) = guard.get_mut(&self.full_key) else {
                    return Ok(false);
                };
                if entry.deadline <= now || entry.token != self.token {
                    return Ok(false);
                }
                entry.deadline = deadline;
                Ok(true)
            }
        }
    }

    /// 仅当锁仍归当前租约持有（令牌匹配且未过期）时原子删除锁并返回 `Ok(true)`；
    /// 已过期或已被他人接管时返回 `Ok(false)`，绝不误删新持有者的锁。
    pub async fn release(mut self) -> Result<bool, RedisError> {
        if self.released {
            return Ok(false);
        }
        let outcome = release_backend(&self.backend, &self.full_key, &self.token).await;
        self.released = true;
        outcome
    }
}

impl Drop for LockLease {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        let token = std::mem::take(&mut self.token);
        match &self.backend {
            LockBackend::Memory(entries) => {
                release_memory(entries, &self.full_key, &token);
            }
            LockBackend::Redis(pool) => {
                let pool = pool.clone();
                let full_key = std::mem::take(&mut self.full_key);
                match tokio::runtime::Handle::try_current() {
                    Ok(runtime) => {
                        runtime.spawn(async move {
                            if let Err(error) = release_redis_lock(&pool, &full_key, &token).await {
                                tracing::warn!(
                                    %error,
                                    "redis: dropped lock lease could not be released; it will expire after ttl"
                                );
                            }
                        });
                    }
                    Err(_) => tracing::warn!(
                        "redis: dropped lock lease without tokio runtime; it will expire after ttl"
                    ),
                }
            }
        }
    }
}

fn acquire_memory(
    entries: &Mutex<HashMap<String, MemoryEntry>>,
    full_key: &str,
    token: &str,
    px: i64,
) -> Result<bool, RedisError> {
    let now = Instant::now();
    let deadline = memory_deadline(now, px)?;
    let mut guard = lock_ignoring_poison(entries);
    if guard.len() >= MEMORY_PRUNE_THRESHOLD {
        guard.retain(|_, entry| entry.deadline > now);
    }
    if let Some(entry) = guard.get(full_key) {
        if entry.deadline > now {
            return Ok(false);
        }
    }
    guard.insert(
        full_key.to_owned(),
        MemoryEntry {
            token: token.to_owned(),
            deadline,
        },
    );
    Ok(true)
}

async fn release_backend(
    backend: &LockBackend,
    full_key: &str,
    token: &str,
) -> Result<bool, RedisError> {
    match backend {
        LockBackend::Redis(pool) => release_redis_lock(pool, full_key, token).await,
        LockBackend::Memory(entries) => Ok(release_memory(entries, full_key, token)),
    }
}

fn release_memory(
    entries: &Mutex<HashMap<String, MemoryEntry>>,
    full_key: &str,
    token: &str,
) -> bool {
    let now = Instant::now();
    let mut guard = lock_ignoring_poison(entries);
    let matches = guard
        .get(full_key)
        .is_some_and(|entry| entry.deadline > now && entry.token == token);
    if matches {
        guard.remove(full_key);
    }
    matches
}
