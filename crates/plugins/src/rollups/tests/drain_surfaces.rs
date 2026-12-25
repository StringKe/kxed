use crate::rollups::RollupsPlugin;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::{ConfigLoader, ProcessLocalSurface};

#[test]
fn rollups_process_local_surfaces_reflects_scheduler_and_shared_cache() {
    let enabled_repo = ConfigLoader::testing().load().unwrap();
    let probe = ProcessLocalProbe::new(enabled_repo, Vec::new());
    let uses = RollupsPlugin::new().process_local_surfaces(&probe).unwrap();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].surface, ProcessLocalSurface::Cache);

    let disabled_repo = ConfigLoader::testing()
        .with_override("rollups.scheduler_enabled", false)
        .unwrap()
        .load()
        .unwrap();
    let disabled_probe = ProcessLocalProbe::new(disabled_repo, Vec::new());
    assert!(
        RollupsPlugin::new()
            .process_local_surfaces(&disabled_probe)
            .unwrap()
            .is_empty()
    );

    #[cfg(feature = "cache")]
    {
        use kxed_core::plugin::PluginId;
        let memory_cache = ConfigLoader::testing()
            .with_override("cache.backend", "memory")
            .unwrap()
            .load()
            .unwrap();
        let mem_probe = ProcessLocalProbe::new(
            memory_cache,
            vec![PluginId::of::<crate::cache::CachePlugin>()],
        );
        let mem_uses = RollupsPlugin::new()
            .process_local_surfaces(&mem_probe)
            .unwrap();
        assert_eq!(mem_uses.len(), 1);
        assert_eq!(mem_uses[0].surface, ProcessLocalSurface::Cache);
    }

    #[cfg(feature = "cache-redis")]
    {
        use kxed_core::plugin::PluginId;
        let redis_no_url = ConfigLoader::testing()
            .with_override("cache.backend", "redis")
            .unwrap()
            .load()
            .unwrap();
        let missing_redis = ProcessLocalProbe::new(
            redis_no_url,
            vec![PluginId::of::<crate::cache::CachePlugin>()],
        );
        let missing_uses = RollupsPlugin::new()
            .process_local_surfaces(&missing_redis)
            .unwrap();
        assert_eq!(
            missing_uses.len(),
            1,
            "cache.backend = redis without RedisPlugin must still report ProcessLocalSurface::Cache"
        );

        let shared_redis = ConfigLoader::testing()
            .with_override("cache.backend", "redis")
            .unwrap()
            .with_override("redis.url", "redis://127.0.0.1:6379")
            .unwrap()
            .load()
            .unwrap();
        let shared_probe = ProcessLocalProbe::new(
            shared_redis,
            vec![
                PluginId::of::<crate::cache::CachePlugin>(),
                PluginId::of::<crate::redis::RedisPlugin>(),
            ],
        );
        assert!(
            RollupsPlugin::new()
                .process_local_surfaces(&shared_probe)
                .unwrap()
                .is_empty()
        );
    }
}

#[cfg(all(feature = "seaorm-sqlite", feature = "testing"))]
mod drain_tests {
    use crate::rollups::scheduler::run_scheduler_round;
    use crate::rollups::{
        DoneDays, MarkRow, RollupEngine, RollupError, RollupLedgerStore, RollupWriteLock, Rollups,
        RollupsConfig, RollupsPlugin, SnapshotBackend, WindowRow,
    };
    use crate::seaorm::SeaOrmPlugin;
    use kxed_core::plugin::{BackgroundDrain, BatchLoopOptions, Plugin, PluginResult, PluginRun};
    use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
    use kxed_core::{ProcessLocalSurface, ProcessRole, ProcessTopology};
    use sea_orm::prelude::DateTimeUtc;
    use sea_orm::{Database, DatabaseConnection, DatabaseTransaction};
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::Notify;

    const SCHEDULER_PERIOD: Duration = Duration::from_millis(20);
    const POLL_STEP: Duration = Duration::from_millis(10);
    const QUIET_WINDOW: Duration = Duration::from_millis(120);

    struct GatedLedgerStore {
        db: Arc<DatabaseConnection>,
        windows: Mutex<BTreeMap<String, WindowRow>>,
        lock: RollupWriteLock,
        done_days: DoneDays,
        ticks: AtomicUsize,
        gate_first: AtomicBool,
        entered: Arc<Notify>,
        release: Arc<Notify>,
    }

    impl GatedLedgerStore {
        fn new(db: Arc<DatabaseConnection>) -> Self {
            Self {
                db,
                windows: Mutex::new(BTreeMap::new()),
                lock: RollupWriteLock::new("test_"),
                done_days: DoneDays::new("test_"),
                ticks: AtomicUsize::new(0),
                gate_first: AtomicBool::new(true),
                entered: Arc::new(Notify::new()),
                release: Arc::new(Notify::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl RollupLedgerStore for GatedLedgerStore {
        fn db(&self) -> &DatabaseConnection {
            &self.db
        }

        fn db_arc(&self) -> Arc<DatabaseConnection> {
            Arc::clone(&self.db)
        }

        fn write_lock(&self) -> &RollupWriteLock {
            &self.lock
        }

        fn done_days(&self) -> &DoneDays {
            &self.done_days
        }

        async fn check_tables(&self) -> Result<(), RollupError> {
            Ok(())
        }

        async fn window_row(&self, rollup: &str) -> Result<Option<WindowRow>, RollupError> {
            Ok(self.windows.lock().unwrap().get(rollup).cloned())
        }

        async fn window_row_within_tx(
            &self,
            _txn: &DatabaseTransaction,
            rollup: &str,
        ) -> Result<Option<WindowRow>, RollupError> {
            self.window_row(rollup).await
        }

        async fn all_window_rows(&self) -> Result<BTreeMap<String, WindowRow>, RollupError> {
            Ok(self.windows.lock().unwrap().clone())
        }

        async fn upsert_window(&self, row: &WindowRow) -> Result<(), RollupError> {
            if self.gate_first.swap(false, Ordering::SeqCst) {
                self.entered.notify_waiters();
                self.release.notified().await;
            }
            self.ticks.fetch_add(1, Ordering::SeqCst);
            self.windows
                .lock()
                .unwrap()
                .insert(row.rollup.clone(), row.clone());
            Ok(())
        }

        async fn upsert_window_within_tx(
            &self,
            _txn: &DatabaseTransaction,
            row: &WindowRow,
        ) -> Result<(), RollupError> {
            self.upsert_window(row).await
        }

        async fn mark_within_tx(
            &self,
            _txn: &DatabaseTransaction,
            _rollup: &str,
            _slice_json: &str,
            _created_at: DateTimeUtc,
        ) -> Result<(), RollupError> {
            Ok(())
        }

        async fn load_marks_within_tx(
            &self,
            _txn: &DatabaseTransaction,
            _rollup: &str,
            _since: Option<DateTimeUtc>,
            _until: DateTimeUtc,
        ) -> Result<Vec<MarkRow>, RollupError> {
            Ok(Vec::new())
        }

        async fn prune_marks_before(&self, _before: DateTimeUtc) -> Result<u64, RollupError> {
            Ok(0)
        }
    }

    #[tokio::test]
    async fn rollups_scheduler_pauses_tracks_in_flight_and_resumes_with_background_drain() {
        let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
        let store = Arc::new(GatedLedgerStore::new(db));
        let engine = RollupEngine::with_ledger_store(
            store.clone(),
            RollupsConfig::default(),
            SnapshotBackend::new(false),
        );
        let rollups = Arc::new(Rollups::new(engine));
        struct FastRollupSchedulerPlugin(Arc<Rollups>);

        impl Plugin for FastRollupSchedulerPlugin {
            async fn start(&mut self, ctx: PluginRun) -> PluginResult {
                let rollups = Arc::clone(&self.0);
                ctx.spawn_batch_worker(
                    "rollups-scheduler",
                    BatchLoopOptions::fixed_rate_skip(SCHEDULER_PERIOD),
                    move |batch_ctx| {
                        let rollups = Arc::clone(&rollups);
                        async move {
                            run_scheduler_round(&rollups, &batch_ctx).await;
                        }
                    },
                )
            }
        }

        let entered = store.entered.notified();
        let mut running = PluginHarness::new()
            .plugin(FastRollupSchedulerPlugin(Arc::clone(&rollups)))
            .boot()
            .await
            .expect("boot fast rollup scheduler with BackgroundDrain");

        let drain = running.require_state::<BackgroundDrain>().unwrap();
        tokio::time::timeout(EVENT_LIMIT, entered)
            .await
            .expect("first rollup scheduler tick must start");
        assert_eq!(drain.in_flight(), 1);

        drain.begin_drain();
        store.release.notify_waiters();
        tokio::time::timeout(EVENT_LIMIT, async {
            while drain.in_flight() != 0 || store.ticks.load(Ordering::SeqCst) < 1 {
                tokio::time::sleep(POLL_STEP).await;
            }
        })
        .await
        .expect("in-flight rollup round must finish and drop guard");

        let count_after_pause = store.ticks.load(Ordering::SeqCst);
        tokio::time::sleep(QUIET_WINDOW).await;
        assert_eq!(
            store.ticks.load(Ordering::SeqCst),
            count_after_pause,
            "draining rollups scheduler must not run new ticks"
        );

        assert!(drain.cancel_drain());
        tokio::time::timeout(EVENT_LIMIT, async {
            while store.ticks.load(Ordering::SeqCst) <= count_after_pause {
                tokio::time::sleep(POLL_STEP).await;
            }
        })
        .await
        .expect("resumed rollups scheduler must continue ticking");

        running.shutdown().await.unwrap();
        assert_eq!(drain.in_flight(), 0);
    }

    #[tokio::test]
    async fn rollups_web_role_boots_without_spawning_scheduler() {
        let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
        let store = Arc::new(GatedLedgerStore::new(db));
        let topology = ProcessTopology::cluster();
        topology.allow_process_local(ProcessLocalSurface::Cache);

        let mut running = PluginHarness::new()
            .state(ProcessRole::Web)
            .topology(topology)
            .config_override("database.url", "sqlite::memory:")
            .config_override("rollups.scheduler_enabled", true)
            .plugin(SeaOrmPlugin::new())
            .plugin(RollupsPlugin::new().with_store(store.clone()))
            .boot()
            .await
            .expect("web role boots cleanly without spawning rollup scheduler");

        tokio::time::sleep(QUIET_WINDOW).await;
        assert_eq!(store.ticks.load(Ordering::SeqCst), 0);
        running.shutdown().await.unwrap();
    }
}
