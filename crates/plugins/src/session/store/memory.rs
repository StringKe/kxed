use crate::session::metrics::EvictionCounters;
use crate::session::{LoadedRecord, SessionBackend, SessionClass, SessionKey, StoredRecord};
use moka::notification::RemovalCause;
use moka::policy::EvictionPolicy;
use moka::sync::Cache;
use moka::Expiry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use tower_sessions::session_store;

/// 进程内内存会话存储后端，为已登录与匿名会话分别维护按记录到期时间和 LRU 淘汰的独立缓存池。
/// 采用纯 LRU 而非 TinyLFU 准入策略，确保新签发 Cookie 的首次写入必定留存。
#[derive(Debug, Clone)]
pub struct MemorySessionStore {
    authenticated: Cache<SessionKey, Entry>,
    anonymous: Cache<SessionKey, Entry>,
    counters: EvictionCounters,
    operations: Arc<Mutex<()>>,
    leases: Arc<Mutex<HashMap<SessionKey, Lease>>>,
}

#[derive(Debug)]
struct Lease {
    owner: u128,
    until: Instant,
}

/// 租约表超过该规模时在加锁路径顺带清理已过期项，防止异常未释放的租约无限累积。
const LEASE_PRUNE_ABOVE: usize = 1_024;

#[derive(Clone, Debug)]
struct Entry {
    bytes: Arc<[u8]>,
    expiry: OffsetDateTime,
}

impl MemorySessionStore {
    /// 按已登录池容量 `authenticated_capacity` 与匿名池容量 `anonymous_capacity` 创建内存存储。
    pub fn new(authenticated_capacity: u64, anonymous_capacity: u64) -> Self {
        let counters = EvictionCounters::default();
        Self {
            authenticated: pool(authenticated_capacity, counters.authenticated.clone()),
            anonymous: pool(anonymous_capacity, counters.anonymous.clone()),
            counters,
            operations: Arc::default(),
            leases: Arc::default(),
        }
    }

    /// 已登录池因容量上限触发淘汰的累计会话数（不含自然到期与显式删除）。
    pub fn evict_total(&self) -> u64 {
        self.counters.authenticated.load(Ordering::Relaxed)
    }

    /// 匿名池因容量上限触发淘汰的累计会话数。
    pub fn anonymous_evict_total(&self) -> u64 {
        self.counters.anonymous.load(Ordering::Relaxed)
    }

    pub(crate) fn eviction_counters(&self) -> EvictionCounters {
        self.counters.clone()
    }

    fn has_live_record(&self, key: &SessionKey) -> bool {
        let now = app_now();
        self.live_in(&self.authenticated, key, now).is_some()
            || self.live_in(&self.anonymous, key, now).is_some()
    }

    fn live_in(
        &self,
        pool: &Cache<SessionKey, Entry>,
        key: &SessionKey,
        now: OffsetDateTime,
    ) -> Option<Entry> {
        let entry = pool.get(key)?;
        if entry.expiry <= now {
            pool.invalidate(key);
            return None;
        }
        Some(entry)
    }

    fn pools(&self, class: SessionClass) -> (&Cache<SessionKey, Entry>, &Cache<SessionKey, Entry>) {
        match class {
            SessionClass::Authenticated => (&self.authenticated, &self.anonymous),
            SessionClass::Anonymous => (&self.anonymous, &self.authenticated),
        }
    }
}

fn pool(capacity: u64, evictions: Arc<AtomicU64>) -> Cache<SessionKey, Entry> {
    Cache::builder()
        .eviction_policy(EvictionPolicy::lru())
        .expire_after(EntryExpiry)
        .eviction_listener(move |_, _, cause| {
            if cause == RemovalCause::Size {
                evictions.fetch_add(1, Ordering::Relaxed);
            }
        })
        .max_capacity(capacity)
        .build()
}

fn entry(record: &StoredRecord) -> Entry {
    Entry {
        bytes: Arc::from(record.bytes.as_slice()),
        expiry: record.expiry,
    }
}

impl SessionBackend for MemorySessionStore {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        let _guard = self
            .operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.has_live_record(&key) {
            return Ok(false);
        }
        let (target, _) = self.pools(record.class);
        target.insert(key, entry(record));
        Ok(true)
    }

    /// 会话认证状态切换时同步失效另一分池中的副本，避免读取到迁移前的数据。
    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        let _guard = self
            .operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (target, other) = self.pools(record.class);
        if self.has_live_record(&key) {
            target.insert(key, entry(record));
            other.invalidate(&key);
        }
        Ok(())
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        let _guard = self
            .operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = app_now();
        let found = self
            .live_in(&self.authenticated, &key, now)
            .or_else(|| self.live_in(&self.anonymous, &key, now));
        Ok(match found {
            None => LoadedRecord::Missing,
            Some(found) if found.bytes.len() > max_bytes => LoadedRecord::Oversized,
            Some(found) => LoadedRecord::Encoded(found.bytes.to_vec()),
        })
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        let _guard = self
            .operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.authenticated.invalidate(&key);
        self.anonymous.invalidate(&key);
        Ok(())
    }

    /// 先推进 moka 待处理的过期与淘汰任务，再汇总两个池内的有效条目数。
    async fn count(&self) -> session_store::Result<Option<u64>> {
        let _guard = self
            .operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.authenticated.run_pending_tasks();
        self.anonymous.run_pending_tasks();
        Ok(Some(
            self.authenticated.entry_count() + self.anonymous.entry_count(),
        ))
    }

    fn supports_lease(&self) -> bool {
        true
    }

    async fn try_lease(
        &self,
        key: SessionKey,
        owner: u128,
        lease_duration: Duration,
    ) -> session_store::Result<bool> {
        let now = Instant::now();
        let mut leases = self.leases.lock().unwrap_or_else(PoisonError::into_inner);
        if leases.len() > LEASE_PRUNE_ABOVE {
            leases.retain(|_, lease| lease.until > now);
        }
        if leases.get(&key).is_some_and(|lease| lease.until > now) {
            return Ok(false);
        }
        let until = now + lease_duration;
        leases.insert(key, Lease { owner, until });
        Ok(true)
    }

    async fn release_lease(&self, key: SessionKey, owner: u128) -> session_store::Result<()> {
        let mut leases = self.leases.lock().unwrap_or_else(PoisonError::into_inner);
        if leases.get(&key).is_some_and(|lease| lease.owner == owner) {
            leases.remove(&key);
        }
        Ok(())
    }
}

fn app_now() -> OffsetDateTime {
    OffsetDateTime::from(kxed_core::clock::now())
}

struct EntryExpiry;

impl EntryExpiry {
    fn remaining(entry: &Entry) -> Duration {
        let remaining = entry.expiry - app_now();
        remaining.try_into().unwrap_or_default()
    }
}

impl Expiry<SessionKey, Entry> for EntryExpiry {
    fn expire_after_create(&self, _: &SessionKey, entry: &Entry, _: Instant) -> Option<Duration> {
        Some(Self::remaining(entry))
    }

    fn expire_after_update(
        &self,
        _: &SessionKey,
        entry: &Entry,
        _: Instant,
        _: Option<Duration>,
    ) -> Option<Duration> {
        Some(Self::remaining(entry))
    }
}
