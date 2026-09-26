use moka::future::Cache;
use moka::notification::RemovalCause;
use moka::policy::EvictionPolicy;
use moka::Expiry;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store;
use tower_sessions::SessionStore;

type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 进程内 session store，记录按自身 expiry 过期。容量满时淘汰最久未访问的 session：
/// moka 默认的 TinyLFU 会拒收访问频率为零的新记录，已下发的 cookie 随后读不到 session。
#[derive(Debug, Clone)]
pub struct MokaStore {
    cache: Cache<Id, Record>,
    evicted: Arc<AtomicU64>,
}

impl MokaStore {
    pub fn new(max_capacity: Option<u64>) -> Self {
        let evicted = Arc::new(AtomicU64::new(0));
        let counter = evicted.clone();
        let builder = Cache::builder()
            .eviction_policy(EvictionPolicy::lru())
            .expire_after(RecordExpiry)
            .eviction_listener(move |_, _, cause| {
                if cause == RemovalCause::Size {
                    counter.fetch_add(1, Ordering::Relaxed);
                }
            });
        let builder = match max_capacity {
            Some(capacity) => builder.max_capacity(capacity),
            None => builder,
        };
        Self {
            cache: builder.build(),
            evicted,
        }
    }

    /// 因容量淘汰的 session 数，不含到期和显式删除；moka 在后续读写的维护步骤里才结算淘汰。
    pub fn evicted(&self) -> u64 {
        self.evicted.load(Ordering::Relaxed)
    }

    pub(crate) fn eviction_counter(&self) -> Arc<AtomicU64> {
        self.evicted.clone()
    }
}

impl SessionStore for MokaStore {
    fn create<'life0, 'life1, 'async_trait>(
        &'life0 self,
        record: &'life1 mut Record,
    ) -> StoreFuture<'async_trait, session_store::Result<()>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            while self.cache.contains_key(&record.id) {
                record.id = Id::default();
            }
            self.cache.insert(record.id, record.clone()).await;
            Ok(())
        })
    }

    fn save<'life0, 'life1, 'async_trait>(
        &'life0 self,
        record: &'life1 Record,
    ) -> StoreFuture<'async_trait, session_store::Result<()>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            self.cache.insert(record.id, record.clone()).await;
            Ok(())
        })
    }

    fn load<'life0, 'life1, 'async_trait>(
        &'life0 self,
        session_id: &'life1 Id,
    ) -> StoreFuture<'async_trait, session_store::Result<Option<Record>>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(self.cache.get(session_id).await) })
    }

    fn delete<'life0, 'life1, 'async_trait>(
        &'life0 self,
        session_id: &'life1 Id,
    ) -> StoreFuture<'async_trait, session_store::Result<()>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            self.cache.invalidate(session_id).await;
            Ok(())
        })
    }
}

struct RecordExpiry;

impl RecordExpiry {
    fn remaining(record: &Record) -> Duration {
        let remaining = record.expiry_date - OffsetDateTime::now_utc();
        remaining.try_into().unwrap_or_default()
    }
}

impl Expiry<Id, Record> for RecordExpiry {
    fn expire_after_create(&self, _: &Id, record: &Record, _: Instant) -> Option<Duration> {
        Some(Self::remaining(record))
    }

    fn expire_after_update(
        &self,
        _: &Id,
        record: &Record,
        _: Instant,
        _: Option<Duration>,
    ) -> Option<Duration> {
        Some(Self::remaining(record))
    }
}
