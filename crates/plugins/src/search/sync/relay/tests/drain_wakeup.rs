use crate::seaorm::SeaOrmPlugin;
use crate::seaorm::sea_orm::DatabaseTransaction;
use crate::search::sync::{
    ClaimedChange, DeadLetter, DeadLetterEntry, DeadLetterReplay, ImportProgress, OutboxBacklog,
    SearchSyncStore, SyncFence, SyncRegistry, SyncStatus, SyncStoreFuture,
};
use crate::search::{Search, SearchError, SearchPlugin};
use kxed_core::plugin::BackgroundDrain;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

const POLL_STEP: Duration = Duration::from_millis(10);
const QUIET_WINDOW: Duration = Duration::from_millis(120);

struct GatedSearchSyncStore {
    next_id: AtomicU64,
    claims: AtomicUsize,
    outbox: Mutex<Vec<ClaimedChange>>,
    gate_first_claim: AtomicBool,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

impl GatedSearchSyncStore {
    fn plain() -> Self {
        Self {
            next_id: AtomicU64::new(0),
            claims: AtomicUsize::new(0),
            outbox: Mutex::new(Vec::new()),
            gate_first_claim: AtomicBool::new(false),
            entered: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
        }
    }

    fn with_first_claim_gate() -> Self {
        Self {
            gate_first_claim: AtomicBool::new(true),
            ..Self::plain()
        }
    }

    fn push_pending(&self, index: &str, key: &str) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) as i64 + 1;
        self.outbox.lock().unwrap().push(ClaimedChange {
            id,
            index: index.to_owned(),
            key: key.to_owned(),
            attempts: 0,
        });
    }

    fn pending_count(&self) -> usize {
        self.outbox.lock().unwrap().len()
    }
}

impl SearchSyncStore for GatedSearchSyncStore {
    fn migrate(&self) -> SyncStoreFuture<'_, Result<(), SearchError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn record_changes<'a>(
        &'a self,
        changes: &'a [(String, String)],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(async move {
            for (index, key) in changes {
                self.push_pending(index, key);
            }
            Ok(())
        })
    }

    fn record_changes_in_tx<'a>(
        &'a self,
        _txn: &'a DatabaseTransaction,
        changes: &'a [(String, String)],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        self.record_changes(changes)
    }

    fn claim<'a>(
        &'a self,
        _token: &'a str,
        _now_ms: i64,
        _lease_until_ms: i64,
        limit: u32,
    ) -> SyncStoreFuture<'a, Result<Vec<ClaimedChange>, SearchError>> {
        Box::pin(async move {
            if self.gate_first_claim.swap(false, Ordering::SeqCst) {
                self.entered.notify_waiters();
                self.release.notified().await;
            }
            self.claims.fetch_add(1, Ordering::SeqCst);
            let mut guard = self.outbox.lock().unwrap();
            let take = guard.len().min(limit as usize);
            let mut claimed: Vec<_> = guard.drain(..take).collect();
            for item in &mut claimed {
                item.attempts += 1;
            }
            Ok(claimed)
        })
    }

    fn delete_claimed<'a>(
        &'a self,
        _token: &'a str,
        ids: &'a [i64],
    ) -> SyncStoreFuture<'a, Result<u64, SearchError>> {
        Box::pin(std::future::ready(Ok(ids.len() as u64)))
    }

    fn release_claimed<'a>(
        &'a self,
        _token: &'a str,
        _ids: &'a [i64],
        _retry_at_ms: i64,
        _error: &'a str,
        _refund: bool,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn surrender<'a>(
        &'a self,
        _tokens: &'a [String],
        _kept: &'a [i64],
        _now_ms: i64,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn reissue<'a>(
        &'a self,
        _token: &'a str,
        _index: &'a str,
        _keys: &'a [String],
        _ids: &'a [i64],
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn pending_upto<'a>(
        &'a self,
        _index: &'a str,
        _seq: i64,
    ) -> SyncStoreFuture<'a, Result<u64, SearchError>> {
        Box::pin(std::future::ready(Ok(0)))
    }

    fn move_claimed_to_dead_letter<'a>(
        &'a self,
        _token: &'a str,
        _dead: Vec<(DeadLetterEntry, Vec<i64>)>,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn list_dead_letters<'a>(
        &'a self,
        _index: &'a str,
        _after: Option<u64>,
        _limit: u64,
    ) -> SyncStoreFuture<'a, Result<Vec<DeadLetter>, SearchError>> {
        Box::pin(std::future::ready(Ok(Vec::new())))
    }

    fn replay_dead_letters<'a>(
        &'a self,
        _index: &'a str,
        _after: Option<u64>,
        _max_rows: u64,
    ) -> SyncStoreFuture<'a, DeadLetterReplay> {
        Box::pin(std::future::ready(DeadLetterReplay::default()))
    }

    fn replay_dead_letters_by_id<'a>(
        &'a self,
        _index: &'a str,
        _ids: &'a [u64],
    ) -> SyncStoreFuture<'a, DeadLetterReplay> {
        Box::pin(std::future::ready(DeadLetterReplay::default()))
    }

    fn sync_status<'a>(
        &'a self,
        _index: &'a str,
    ) -> SyncStoreFuture<'a, Result<SyncStatus, SearchError>> {
        Box::pin(async move {
            Ok(SyncStatus {
                pending: self.pending_count() as u64,
                oldest_pending: None,
                dead_letters: 0,
                import: None,
            })
        })
    }

    fn outbox_backlogs(
        &self,
    ) -> SyncStoreFuture<'_, Result<HashMap<String, OutboxBacklog>, SearchError>> {
        Box::pin(std::future::ready(Ok(HashMap::new())))
    }

    fn fences(&self) -> SyncStoreFuture<'_, Result<HashMap<String, SyncFence>, SearchError>> {
        Box::pin(std::future::ready(Ok(HashMap::new())))
    }

    fn allocate_seq(&self) -> SyncStoreFuture<'_, Result<i64, SearchError>> {
        Box::pin(async move { Ok(self.next_id.fetch_add(1, Ordering::SeqCst) as i64 + 1) })
    }

    fn start_import<'a>(
        &'a self,
        _index: &'a str,
        _target: &'a str,
    ) -> SyncStoreFuture<'a, Result<ImportProgress, SearchError>> {
        Box::pin(std::future::ready(Err(SearchError::Unsupported(
            "gated store".to_owned(),
        ))))
    }

    fn load_progress<'a>(
        &'a self,
        _target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<ImportProgress>, SearchError>> {
        Box::pin(std::future::ready(Ok(None)))
    }

    fn running_rebuild<'a>(
        &'a self,
        _index: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<ImportProgress>, SearchError>> {
        Box::pin(std::future::ready(Ok(None)))
    }

    fn commit_import_page<'a>(
        &'a self,
        _target: &'a str,
        _started_seq: u64,
        _last_key: &'a str,
        _from_rows: u64,
        _scanned_rows: u64,
        _changed: &'a [(String, String)],
        _dead: &'a [DeadLetterEntry],
    ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn previous_index<'a>(
        &'a self,
        _target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<Option<String>>, SearchError>> {
        Box::pin(std::future::ready(Ok(None)))
    }

    fn record_previous_index<'a>(
        &'a self,
        _target: &'a str,
        _previous: Option<&'a str>,
    ) -> SyncStoreFuture<'a, Result<(), SearchError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn abandon_rebuild<'a>(
        &'a self,
        _target: &'a str,
    ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
        Box::pin(std::future::ready(Ok(false)))
    }

    fn transition_progress<'a>(
        &'a self,
        _target: &'a str,
        _from: &'a str,
        _to: &'a str,
    ) -> SyncStoreFuture<'a, Result<bool, SearchError>> {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn progress_stage<'a>(
        &'a self,
        _target: &'a str,
    ) -> SyncStoreFuture<'a, Result<Option<String>, SearchError>> {
        Box::pin(std::future::ready(Ok(None)))
    }
}

#[tokio::test]
async fn sync_relay_pauses_tracks_in_flight_and_resumes_with_background_drain() {
    let store = Arc::new(GatedSearchSyncStore::with_first_claim_gate());
    let entered = store.entered.notified();

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .config_override("search.sync.poll_interval", "25s")
        .plugin(SeaOrmPlugin::new())
        .plugin(
            SearchPlugin::new()
                .with_sync(SyncRegistry::new())
                .with_sync_store(store.clone()),
        )
        .boot()
        .await
        .expect("boot search plugin with BackgroundDrain");

    let drain = running.require_state::<BackgroundDrain>().unwrap();
    tokio::time::timeout(EVENT_LIMIT, entered)
        .await
        .expect("first sync relay round must enter claim");
    assert_eq!(drain.in_flight(), 1);

    drain.begin_drain();
    store.release.notify_waiters();
    tokio::time::timeout(EVENT_LIMIT, async {
        while drain.in_flight() != 0 || store.claims.load(Ordering::SeqCst) < 1 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("in-flight round must complete and release guard");

    let search = running.require_state::<Search>().unwrap();
    store.push_pending("articles", "doc-paused");
    search.notify_relay();
    tokio::time::sleep(QUIET_WINDOW).await;
    assert_eq!(
        store.claims.load(Ordering::SeqCst),
        1,
        "draining sync relay must not claim new rows"
    );
    assert_eq!(store.pending_count(), 1);

    assert!(drain.cancel_drain());
    tokio::time::timeout(EVENT_LIMIT, async {
        while store.pending_count() > 0 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("resumed sync relay must claim queued change immediately");

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn search_sync_without_redis_falls_back_to_local_notify() {
    let store = Arc::new(GatedSearchSyncStore::plain());
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .config_override("search.sync.poll_interval", "25s")
        .plugin(SeaOrmPlugin::new())
        .plugin(
            SearchPlugin::new()
                .with_sync(SyncRegistry::new())
                .with_sync_store(store.clone()),
        )
        .boot()
        .await
        .expect("boot search plugin without redis");

    tokio::time::timeout(EVENT_LIMIT, async {
        while store.claims.load(Ordering::SeqCst) < 1 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("initial round runs");

    let search = running.require_state::<Search>().unwrap();
    store.push_pending("articles", "doc-local");
    search.notify_relay();
    tokio::time::timeout(EVENT_LIMIT, async {
        while store.pending_count() > 0 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("local Notify must wake search sync relay without waiting 25s poll_interval");

    running.shutdown().await.unwrap();
}

#[cfg(feature = "redis")]
#[tokio::test]
async fn search_sync_redis_wakeup_across_web_and_worker_handles() {
    use crate::outbox::wakeup::mock_server::MockRedisPubsubServer;
    use crate::outbox::wakeup_channel_name;
    use crate::redis::RedisPlugin;
    use kxed_core::ProcessRole;

    let server = MockRedisPubsubServer::start().await;
    let channel = wakeup_channel_name(Some("catalog"), "search_sync");
    let shared_store = Arc::new(GatedSearchSyncStore::plain());

    let mut worker = PluginHarness::new()
        .state(ProcessRole::Worker)
        .config_override("app.slug", "catalog")
        .config_override("database.url", "sqlite::memory:")
        .config_override("redis.url", server.url())
        .config_override("redis.pool_size", 1)
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .config_override("search.sync.poll_interval", "25s")
        .plugin(SeaOrmPlugin::new())
        .plugin(RedisPlugin::new())
        .plugin(
            SearchPlugin::new()
                .with_sync(SyncRegistry::new())
                .with_sync_store(shared_store.clone()),
        )
        .boot()
        .await
        .expect("boot worker search plugin with redis");

    tokio::time::timeout(EVENT_LIMIT, server.wait_for_subscriber(&channel))
        .await
        .expect("worker search relay must subscribe to derived redis channel");
    tokio::time::timeout(EVENT_LIMIT, async {
        while shared_store.claims.load(Ordering::SeqCst) < 1 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("worker initial idle round completes");

    let mut web = PluginHarness::new()
        .state(ProcessRole::Web)
        .config_override("app.slug", "catalog")
        .config_override("database.url", "sqlite::memory:")
        .config_override("redis.url", server.url())
        .config_override("redis.pool_size", 1)
        .config_override("search.engine", "memory")
        .config_override("search.sync.enabled", true)
        .config_override("search.sync.poll_interval", "25s")
        .plugin(SeaOrmPlugin::new())
        .plugin(RedisPlugin::new())
        .plugin(
            SearchPlugin::new()
                .with_sync(SyncRegistry::new())
                .with_sync_store(shared_store.clone()),
        )
        .boot()
        .await
        .expect("boot web search plugin with redis");

    let web_search = web.require_state::<Search>().unwrap();
    assert_eq!(web_search.wakeup().redis_channel(), Some(channel.as_str()));
    shared_store.push_pending("articles", "doc-cross");
    web_search.notify_relay();

    tokio::time::timeout(EVENT_LIMIT, async {
        while shared_store.pending_count() > 0 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("web notify_relay must wake worker search relay across Redis within EVENT_LIMIT");

    web.shutdown().await.unwrap();
    worker.shutdown().await.unwrap();
}
