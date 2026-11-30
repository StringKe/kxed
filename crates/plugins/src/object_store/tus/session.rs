use super::TusError;
use crate::cache::{Cache, CacheLock, MAX_TTL};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// 逻辑过期后元数据在 Cache 里多保留的时间，确保 `sweep_expired` 仍能读出 `multipart_id` 完成清理。
const SWEEP_RETENTION_GRACE: Duration = Duration::from_secs(24 * 3600);
const DEFAULT_CACHE_PREFIX: &str = "kxed:tus";

/// 会话绑定的后端暂存与分片状态，序列化进入共享会话存储以支持跨节点续传。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum TusStorageState {
    LocalFile {
        staging_name: String,
    },
    SingleStaging {
        tail_key: String,
        tail_len: u64,
    },
    Multipart {
        multipart_id: String,
        tail_key: String,
        tail_len: u64,
        parts: Vec<String>,
    },
}

/// 单个 TUS 上传会话的持久化状态。
#[non_exhaustive]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TusSession {
    pub upload_id: String,
    pub target_path: String,
    pub upload_length: u64,
    pub offset: u64,
    pub version: u64,
    pub metadata: BTreeMap<String, String>,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
    pub(crate) storage: TusStorageState,
    /// 读取时的原始序列化字节，供 `Cache::compare_and_swap` 做字节级乐观锁比对。
    #[serde(skip)]
    pub(crate) snapshot: Vec<u8>,
}

impl TusSession {
    pub fn is_expired_at(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }

    pub(crate) fn expires_at_secs(&self) -> u64 {
        self.expires_at_ms / 1_000
    }
}

/// 单会话写互斥锁守卫。
#[async_trait]
pub trait TusSessionLock: Send {
    async fn release(self: Box<Self>) -> Result<(), TusError>;
}

/// TUS 上传会话与分布式写锁存储抽象，默认实现 [`CacheTusSessionStore`] 统一兼容 Memory 与 Redis 集群。
#[async_trait]
pub trait TusSessionStore: Send + Sync + 'static {
    /// 创建新会话并登记过期索引；`upload_id` 已存在返回 `Ok(false)`。
    async fn create(&self, session: &TusSession, retention: Duration) -> Result<bool, TusError>;

    /// 读取会话；不存在返回 `Ok(None)`。
    async fn get(&self, upload_id: &str) -> Result<Option<TusSession>, TusError>;

    /// 乐观锁更新会话：存储中的当前版本仍匹配 `previous` 时写入 `next` 并返回 `Ok(true)`。
    async fn compare_and_swap(
        &self,
        previous: &TusSession,
        next: &TusSession,
        retention: Duration,
    ) -> Result<bool, TusError>;

    /// 删除会话并移出过期索引。
    async fn delete(&self, upload_id: &str) -> Result<(), TusError>;

    /// 等待获取按 `upload_id` 隔离的分布式互斥锁；超时返回 [`TusError::Busy`]。
    async fn lock(
        &self,
        upload_id: &str,
        ttl: Duration,
        wait: Duration,
    ) -> Result<Box<dyn TusSessionLock>, TusError>;

    /// 非阻塞尝试获取锁，供后台过期清理避让正在进行的写入。
    async fn try_lock(
        &self,
        upload_id: &str,
        ttl: Duration,
    ) -> Result<Option<Box<dyn TusSessionLock>>, TusError>;

    /// 返回最多 `limit` 个 `expires_at_ms <= now_ms` 的待清理 `upload_id`。
    async fn list_expired(&self, now_ms: u64, limit: usize) -> Result<Vec<String>, TusError>;
}

/// 计算物理缓存保留期：比逻辑有效期更长，保证过期扫描能取到待清理的 `multipart_id` 与暂存路径。
pub(crate) fn storage_retention(session_lifetime: Duration) -> Duration {
    session_lifetime
        .saturating_add(SWEEP_RETENTION_GRACE)
        .min(MAX_TTL)
}

/// 基于 [`Cache`] 与 [`CacheLock`] 的默认会话存储实现，支持单机 Moka 与集群 Redis。
#[derive(Clone)]
pub struct CacheTusSessionStore {
    cache: Cache,
    prefix: String,
}

impl CacheTusSessionStore {
    pub fn new(cache: Cache) -> Self {
        Self {
            cache,
            prefix: DEFAULT_CACHE_PREFIX.to_owned(),
        }
    }

    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    fn session_key(&self, upload_id: &str) -> String {
        format!("{}:session:{upload_id}", self.prefix)
    }

    fn lock_key(&self, upload_id: &str) -> String {
        format!("{}:lock:{upload_id}", self.prefix)
    }

    fn index_name(&self) -> String {
        format!("{}:expiring", self.prefix)
    }
}

struct CacheSessionLockGuard(CacheLock);

#[async_trait]
impl TusSessionLock for CacheSessionLockGuard {
    async fn release(self: Box<Self>) -> Result<(), TusError> {
        let _ = self.0.release().await.map_err(TusError::from_cache)?;
        Ok(())
    }
}

/// SortedSet `top(n)` 按分数降序返回，取负的到期毫秒时间戳即可让最早过期的会话排在最前。
fn expiry_score(expires_at_ms: u64) -> i64 {
    let clamped = expires_at_ms.min(i64::MAX as u64) as i64;
    -clamped
}

#[async_trait]
impl TusSessionStore for CacheTusSessionStore {
    async fn create(&self, session: &TusSession, retention: Duration) -> Result<bool, TusError> {
        let encoded = serde_json::to_vec(session)
            .map_err(|error| TusError::SessionFailed(error.to_string()))?;
        let inserted = self
            .cache
            .insert_if_absent(self.session_key(&session.upload_id), encoded, retention)
            .await
            .map_err(TusError::from_cache)?;
        if inserted {
            let index = self.cache.sorted(&self.index_name());
            if let Err(error) = index
                .add(&session.upload_id, expiry_score(session.expires_at_ms))
                .await
            {
                let _ = self
                    .cache
                    .invalidate(&self.session_key(&session.upload_id))
                    .await;
                return Err(TusError::from_cache(error));
            }
        }
        Ok(inserted)
    }

    async fn get(&self, upload_id: &str) -> Result<Option<TusSession>, TusError> {
        let Some(raw) = self
            .cache
            .get(&self.session_key(upload_id))
            .await
            .map_err(TusError::from_cache)?
        else {
            return Ok(None);
        };
        let mut session: TusSession = serde_json::from_slice(&raw)
            .map_err(|error| TusError::SessionFailed(error.to_string()))?;
        session.snapshot = raw.to_vec();
        Ok(Some(session))
    }

    async fn compare_and_swap(
        &self,
        previous: &TusSession,
        next: &TusSession,
        retention: Duration,
    ) -> Result<bool, TusError> {
        let expected_owned;
        let expected: &[u8] = if !previous.snapshot.is_empty() {
            &previous.snapshot
        } else {
            expected_owned = serde_json::to_vec(previous)
                .map_err(|error| TusError::SessionFailed(error.to_string()))?;
            &expected_owned
        };
        let encoded =
            serde_json::to_vec(next).map_err(|error| TusError::SessionFailed(error.to_string()))?;
        let swapped = self
            .cache
            .compare_and_swap(
                self.session_key(&next.upload_id),
                Some(expected),
                encoded,
                retention,
            )
            .await
            .map_err(TusError::from_cache)?;
        if swapped {
            let index = self.cache.sorted(&self.index_name());
            index
                .add(&next.upload_id, expiry_score(next.expires_at_ms))
                .await
                .map_err(TusError::from_cache)?;
        }
        Ok(swapped)
    }

    async fn delete(&self, upload_id: &str) -> Result<(), TusError> {
        self.cache
            .invalidate(&self.session_key(upload_id))
            .await
            .map_err(TusError::from_cache)?;
        let index = self.cache.sorted(&self.index_name());
        let _ = index
            .remove(upload_id)
            .await
            .map_err(TusError::from_cache)?;
        Ok(())
    }

    async fn lock(
        &self,
        upload_id: &str,
        ttl: Duration,
        wait: Duration,
    ) -> Result<Box<dyn TusSessionLock>, TusError> {
        let guard = self
            .cache
            .block(self.lock_key(upload_id), ttl, wait)
            .await
            .map_err(TusError::from_cache)?;
        Ok(Box::new(CacheSessionLockGuard(guard)))
    }

    async fn try_lock(
        &self,
        upload_id: &str,
        ttl: Duration,
    ) -> Result<Option<Box<dyn TusSessionLock>>, TusError> {
        let guard = self
            .cache
            .try_lock(self.lock_key(upload_id), ttl)
            .await
            .map_err(TusError::from_cache)?;
        Ok(guard.map(|lock| Box::new(CacheSessionLockGuard(lock)) as Box<dyn TusSessionLock>))
    }

    async fn list_expired(&self, now_ms: u64, limit: usize) -> Result<Vec<String>, TusError> {
        let index = self.cache.sorted(&self.index_name());
        let cutoff = expiry_score(now_ms);
        let candidates = index.top(limit).await.map_err(TusError::from_cache)?;
        let mut expired = Vec::new();
        for (upload_id, score) in candidates {
            if score >= cutoff {
                expired.push(upload_id);
            } else {
                break;
            }
        }
        Ok(expired)
    }
}
