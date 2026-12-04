use crate::cache::{Cache, CacheError};
use crate::otp::OtpError;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

const LOCAL_LOCK_SHARDS: usize = 64;
const DEFAULT_LOCK_TTL: Duration = Duration::from_secs(5);
const DEFAULT_LOCK_WAIT: Duration = Duration::from_secs(5);

/// Object-safe 异步存储返回类型，供 [`OtpService`](crate::otp::OtpService) 以 `Arc<dyn OtpStore>` 持有任意后端。
pub type OtpStoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 持久化的 OTP 记录（仅存加盐 SHA-256 摘要，不含明文验证码）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtpRecord {
    /// 业务场景域标识。
    pub purpose: String,
    /// 目标标识（手机号、邮箱、用户 ID 或订单号等）。
    pub target: String,
    /// 域隔离加盐 SHA-256 十六进制摘要。
    pub code_hash: String,
    /// 每次签发独立生成的随机盐（十六进制）。
    pub salt: String,
    /// 校验前是否折叠 ASCII 大写（`UrlToken` 恒为 `false`）。
    pub case_insensitive: bool,
    /// 已累计的失败校验次数。
    pub attempts: u32,
    /// 允许的最大失败校验次数。
    pub max_attempts: u32,
    /// 签发时透传的业务元数据。
    pub metadata: Option<serde_json::Value>,
    /// 签发时刻（Unix 毫秒时间戳）。
    pub issued_at_ms: i64,
    /// 有效期截止时刻（Unix 毫秒时间戳）。
    pub expires_at_ms: i64,
    /// 重发冷却截止时刻（Unix 毫秒时间戳）。
    pub cooldown_until_ms: i64,
}

impl fmt::Debug for OtpRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OtpRecord")
            .field("purpose", &self.purpose)
            .field("target", &self.target)
            .field("code_hash", &"[redacted]")
            .field("salt", &"[redacted]")
            .field("case_insensitive", &self.case_insensitive)
            .field("attempts", &self.attempts)
            .field("max_attempts", &self.max_attempts)
            .field("metadata", &self.metadata)
            .field("issued_at_ms", &self.issued_at_ms)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("cooldown_until_ms", &self.cooldown_until_ms)
            .finish()
    }
}

/// 原子临界区内对单条 OTP 存储记录执行的写动作。
#[derive(Debug)]
pub enum OtpStoreMutation {
    /// 保持现有存储记录不变。
    Keep,
    /// 写入或覆盖为新记录，并按 `ttl` 设置存储过期时长。
    Save { record: OtpRecord, ttl: Duration },
    /// 删除现有记录。
    Delete,
}

/// [`OtpStore::transact`] 回调返回的持久化指令与业务结局。
#[derive(Debug)]
pub struct OtpStoreDecision {
    /// 对底层存储执行的动作。
    pub mutation: OtpStoreMutation,
    /// 动作落盘后返回给上层的记录或业务错误。
    pub outcome: Result<Option<OtpRecord>, OtpError>,
}

/// 可插拔的 OTP 存储后端契约；默认实现为 [`CacheOtpStore`]，业务亦可自插数据库审计表存储。
pub trait OtpStore: Send + Sync + 'static {
    /// 读取 `storage_key` 对应的当前记录（不存在或已过期返回 `Ok(None)`）。
    fn load<'a>(
        &'a self,
        storage_key: &'a str,
    ) -> OtpStoreFuture<'a, Result<Option<OtpRecord>, OtpError>>;

    /// 写入或覆盖 `storage_key` 对应的记录，并设置存储存活时长 `ttl`。
    fn save<'a>(
        &'a self,
        storage_key: &'a str,
        record: OtpRecord,
        ttl: Duration,
    ) -> OtpStoreFuture<'a, Result<(), OtpError>>;

    /// 删除 `storage_key` 对应的记录（记录不存在时亦幂等返回 `Ok(())`）。
    fn delete<'a>(&'a self, storage_key: &'a str) -> OtpStoreFuture<'a, Result<(), OtpError>>;

    /// 在针对 `storage_key` 的互斥临界区内原子读取当前记录、计算决策并应用变更，防止并发验证双花。
    /// 自定义 [`OtpStore`] 必须覆写本方法以提供原子读-改-写保证；默认实现无并发控制，仅限单线程测试，不可用于生产。
    fn transact<'a>(
        &'a self,
        storage_key: &'a str,
        decide: Box<dyn FnOnce(Option<OtpRecord>) -> OtpStoreDecision + Send + 'a>,
    ) -> OtpStoreFuture<'a, Result<Option<OtpRecord>, OtpError>> {
        Box::pin(async move {
            let current = self.load(storage_key).await?;
            let decision = decide(current);
            match decision.mutation {
                OtpStoreMutation::Keep => {}
                OtpStoreMutation::Save { record, ttl } => {
                    self.save(storage_key, record, ttl).await?;
                }
                OtpStoreMutation::Delete => {
                    self.delete(storage_key).await?;
                }
            }
            decision.outcome
        })
    }
}

/// 基于 [`Cache`] 与 [`CacheLock`](crate::cache::CacheLock) 的默认 OTP 存储，自动继承 Moka 内存与 Redis 集群后端。
#[derive(Clone)]
pub struct CacheOtpStore {
    cache: Arc<Cache>,
    key_prefix: String,
    local_locks: Arc<[Mutex<()>; LOCAL_LOCK_SHARDS]>,
    lock_ttl: Duration,
    lock_wait: Duration,
}

impl CacheOtpStore {
    /// 以给定的 [`Cache`] 句柄与键名前缀构造存储实例。
    pub fn new(cache: Arc<Cache>, key_prefix: impl Into<String>) -> Self {
        let local_locks = Arc::new(std::array::from_fn(|_| Mutex::new(())));
        Self {
            cache,
            key_prefix: key_prefix.into(),
            local_locks,
            lock_ttl: DEFAULT_LOCK_TTL,
            lock_wait: DEFAULT_LOCK_WAIT,
        }
    }

    /// 覆盖单次互斥操作持有的分布式锁租约时长。
    pub fn with_lock_ttl(mut self, ttl: Duration) -> Self {
        self.lock_ttl = ttl;
        self
    }

    /// 覆盖并发竞争时等待获取分布式锁的最长时长。
    pub fn with_lock_wait(mut self, wait: Duration) -> Self {
        self.lock_wait = wait;
        self
    }

    fn record_key(&self, storage_key: &str) -> String {
        format!("{}:rec:{storage_key}", self.key_prefix)
    }

    fn lock_key(&self, storage_key: &str) -> String {
        format!("{}:lock:{storage_key}", self.key_prefix)
    }

    fn local_shard(&self, storage_key: &str) -> &Mutex<()> {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in storage_key.as_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        &self.local_locks[(hash as usize) % LOCAL_LOCK_SHARDS]
    }

    async fn load_raw_with_bytes(
        &self,
        storage_key: &str,
    ) -> Result<Option<(OtpRecord, Vec<u8>)>, OtpError> {
        let key = self.record_key(storage_key);
        let Some(bytes) = self.cache.get(&key).await? else {
            return Ok(None);
        };
        let record = serde_json::from_slice(&bytes).map_err(|error| OtpError::Store {
            message: format!("corrupted otp record: {error}"),
        })?;
        Ok(Some((record, bytes.to_vec())))
    }

    async fn load_raw(&self, storage_key: &str) -> Result<Option<OtpRecord>, OtpError> {
        Ok(self
            .load_raw_with_bytes(storage_key)
            .await?
            .map(|(record, _)| record))
    }

    async fn save_raw(
        &self,
        storage_key: &str,
        record: &OtpRecord,
        ttl: Duration,
    ) -> Result<(), OtpError> {
        let key = self.record_key(storage_key);
        let payload = serde_json::to_vec(record).map_err(|error| OtpError::Store {
            message: format!("failed to serialize otp record: {error}"),
        })?;
        self.cache.insert_with_ttl(key, payload, ttl).await?;
        Ok(())
    }

    async fn save_if_unchanged(
        &self,
        storage_key: &str,
        expected: Option<&[u8]>,
        record: &OtpRecord,
        ttl: Duration,
    ) -> Result<(), OtpError> {
        let key = self.record_key(storage_key);
        let payload = serde_json::to_vec(record).map_err(|error| OtpError::Store {
            message: format!("failed to serialize otp record: {error}"),
        })?;
        let swapped = self
            .cache
            .compare_and_swap(key, expected, payload, ttl)
            .await?;
        if !swapped {
            return Err(OtpError::Busy);
        }
        Ok(())
    }

    async fn delete_raw(&self, storage_key: &str) -> Result<(), OtpError> {
        let key = self.record_key(storage_key);
        self.cache.invalidate(&key).await?;
        Ok(())
    }

    async fn delete_if_unchanged(
        &self,
        storage_key: &str,
        expected: Option<&[u8]>,
    ) -> Result<(), OtpError> {
        let Some(expected_bytes) = expected else {
            return Ok(());
        };
        let expected_str =
            std::str::from_utf8(expected_bytes).map_err(|error| OtpError::Store {
                message: format!("corrupted non-utf8 otp record: {error}"),
            })?;
        let key = self.record_key(storage_key);
        let removed = self.cache.remove_if_equal(&key, expected_str).await?;
        if !removed {
            return Err(OtpError::Busy);
        }
        Ok(())
    }
}

impl OtpStore for CacheOtpStore {
    fn load<'a>(
        &'a self,
        storage_key: &'a str,
    ) -> OtpStoreFuture<'a, Result<Option<OtpRecord>, OtpError>> {
        Box::pin(async move { self.load_raw(storage_key).await })
    }

    fn save<'a>(
        &'a self,
        storage_key: &'a str,
        record: OtpRecord,
        ttl: Duration,
    ) -> OtpStoreFuture<'a, Result<(), OtpError>> {
        Box::pin(async move { self.save_raw(storage_key, &record, ttl).await })
    }

    fn delete<'a>(&'a self, storage_key: &'a str) -> OtpStoreFuture<'a, Result<(), OtpError>> {
        Box::pin(async move { self.delete_raw(storage_key).await })
    }

    fn transact<'a>(
        &'a self,
        storage_key: &'a str,
        decide: Box<dyn FnOnce(Option<OtpRecord>) -> OtpStoreDecision + Send + 'a>,
    ) -> OtpStoreFuture<'a, Result<Option<OtpRecord>, OtpError>> {
        Box::pin(async move {
            // 先过进程内定长分片锁，同进程高并发验证直接排队而不触发 50ms 缓存锁轮询风暴。
            let _local_guard = self.local_shard(storage_key).lock().await;
            let lock_key = self.lock_key(storage_key);
            let lock = self
                .cache
                .block(lock_key, self.lock_ttl, self.lock_wait)
                .await
                .map_err(|error| match error {
                    CacheError::LockTimeout => OtpError::Busy,
                    other => OtpError::Cache(other),
                })?;

            // 锁内读回原字节，落盘或删除时通过 CAS / remove_if_equal 校验原值未变化，
            // 即使读写之间越过锁租约期限，旧持有者也绝不会双花消费或覆盖新记录。
            let result = match self.load_raw_with_bytes(storage_key).await {
                Ok(loaded) => {
                    let (current, current_bytes) = match loaded {
                        Some((record, bytes)) => (Some(record), Some(bytes)),
                        None => (None, None),
                    };
                    let decision = decide(current);
                    let applied = match decision.mutation {
                        OtpStoreMutation::Keep => Ok(()),
                        OtpStoreMutation::Save { record, ttl } => {
                            self.save_if_unchanged(
                                storage_key,
                                current_bytes.as_deref(),
                                &record,
                                ttl,
                            )
                            .await
                        }
                        OtpStoreMutation::Delete => {
                            self.delete_if_unchanged(storage_key, current_bytes.as_deref())
                                .await
                        }
                    };
                    applied.and(decision.outcome)
                }
                Err(error) => Err(error),
            };

            if let Err(error) = lock.release().await {
                tracing::warn!(
                    error = %error,
                    "otp cache lock release failed; lock will expire with its ttl"
                );
            }
            result
        })
    }
}
