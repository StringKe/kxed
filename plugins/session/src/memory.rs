use crate::metrics::EvictionCounters;
use crate::{LoadedRecord, SessionBackend, SessionClass, SessionKey, StoredRecord};
use moka::future::Cache;
use moka::notification::RemovalCause;
use moka::policy::EvictionPolicy;
use moka::Expiry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use tower_sessions::session_store;

/// 进程内 session backend，已登录与匿名记录各占一个按 record expiry 过期的 LRU 池。
/// 匿名池满只淘汰匿名记录；moka 默认的 TinyLFU 会拒收访问频率为零的新记录，已下发的 cookie 随后读不到 session。
#[derive(Debug, Clone)]
pub struct MemorySessionStore {
    authenticated: Cache<SessionKey, Entry>,
    anonymous: Cache<SessionKey, Entry>,
    counters: EvictionCounters,
}

#[derive(Clone, Debug)]
struct Entry {
    bytes: Arc<[u8]>,
    expiry: OffsetDateTime,
}

impl MemorySessionStore {
    pub fn new(authenticated_capacity: u64, anonymous_capacity: u64) -> Self {
        let counters = EvictionCounters::default();
        Self {
            authenticated: pool(authenticated_capacity, counters.authenticated.clone()),
            anonymous: pool(anonymous_capacity, counters.anonymous.clone()),
            counters,
        }
    }

    /// 已登录池因容量淘汰的 session 数，不含到期和显式删除；moka 在后续读写的维护步骤里才结算淘汰。
    pub fn evict_total(&self) -> u64 {
        self.counters.authenticated.load(Ordering::Relaxed)
    }

    /// 匿名池因容量淘汰的 session 数。
    pub fn anonymous_evict_total(&self) -> u64 {
        self.counters.anonymous.load(Ordering::Relaxed)
    }

    pub(crate) fn eviction_counters(&self) -> EvictionCounters {
        self.counters.clone()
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
        if self.authenticated.contains_key(&key) || self.anonymous.contains_key(&key) {
            return Ok(false);
        }
        let (target, _) = self.pools(record.class);
        target.insert(key, entry(record)).await;
        Ok(true)
    }

    /// 登录或登出后同一 id 换池，旧池里的副本必须移除，否则 load 可能读到换池前的内容。
    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        let (target, other) = self.pools(record.class);
        target.insert(key, entry(record)).await;
        other.invalidate(&key).await;
        Ok(())
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        let found = match self.authenticated.get(&key).await {
            Some(found) => Some(found),
            None => self.anonymous.get(&key).await,
        };
        Ok(match found {
            None => LoadedRecord::Missing,
            Some(found) if found.bytes.len() > max_bytes => LoadedRecord::Oversized,
            Some(found) => LoadedRecord::Encoded(found.bytes.to_vec()),
        })
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.authenticated.invalidate(&key).await;
        self.anonymous.invalidate(&key).await;
        Ok(())
    }

    /// 只数本进程内存里的记录；先结算 moka 推迟的到期与淘汰，计数才不含已失效的记录。
    async fn count(&self) -> session_store::Result<Option<u64>> {
        self.authenticated.run_pending_tasks().await;
        self.anonymous.run_pending_tasks().await;
        Ok(Some(
            self.authenticated.entry_count() + self.anonymous.entry_count(),
        ))
    }
}

struct EntryExpiry;

impl EntryExpiry {
    fn remaining(entry: &Entry) -> Duration {
        let remaining = entry.expiry - OffsetDateTime::now_utc();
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
