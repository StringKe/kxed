use super::run_primary_health_loop;
use crate::seaorm::pool::health::ProbeError;
use kxed_core::plugin::{Plugin, PluginResult, PluginRun};
use kxed_core::testing::{PluginHarness, geometric_midpoint};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::time::sleep;

const PRIMARY_INTERVAL: Duration = Duration::from_millis(20);
const NAMED_STALL: Duration = Duration::from_millis(800);

struct DecoupledHealthProbePlugin {
    primary_healthy: Arc<AtomicBool>,
    named_stalled: Arc<AtomicBool>,
    interval: Duration,
    named_stall: Duration,
}

impl Plugin for DecoupledHealthProbePlugin {
    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let health = ctx.health();
        let stop = ctx.stop_token();
        let interval = self.interval;
        let primary_healthy = Arc::clone(&self.primary_healthy);
        let named_stalled = Arc::clone(&self.named_stalled);
        let named_stall = self.named_stall;

        let named_stop = stop.clone();
        ctx.spawn("database-named-health", async move {
            loop {
                tokio::select! {
                    _ = named_stop.cancelled() => return Ok(()),
                    _ = async {
                        if named_stalled.load(Ordering::SeqCst) {
                            sleep(named_stall).await;
                        }
                    } => {}
                }
                tokio::select! {
                    _ = named_stop.cancelled() => return Ok(()),
                    _ = sleep(interval) => {}
                }
            }
        })?;

        ctx.spawn("database-health", async move {
            run_primary_health_loop(health, stop, interval, 1, || {
                let primary_healthy = Arc::clone(&primary_healthy);
                async move {
                    if primary_healthy.load(Ordering::SeqCst) {
                        Ok(())
                    } else {
                        Err(ProbeError::TimedOut)
                    }
                }
            })
            .await
        })
    }
}

async fn wait_for_readiness(
    running: &kxed_core::testing::RunningPluginHarness,
    expected: bool,
    limit: Duration,
) -> Duration {
    let started = Instant::now();
    loop {
        if running.readiness().is_every_plugin_ready() == expected {
            return started.elapsed();
        }
        assert!(
            started.elapsed() < limit,
            "readiness did not reach {expected} within {limit:?}"
        );
        sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn primary_readiness_degrades_and_recovers_without_waiting_for_stalled_named_pool() {
    let primary_healthy = Arc::new(AtomicBool::new(true));
    let named_stalled = Arc::new(AtomicBool::new(true));
    let fast_bound = geometric_midpoint(PRIMARY_INTERVAL, NAMED_STALL);
    let plugin = DecoupledHealthProbePlugin {
        primary_healthy: Arc::clone(&primary_healthy),
        named_stalled: Arc::clone(&named_stalled),
        interval: PRIMARY_INTERVAL,
        named_stall: NAMED_STALL,
    };

    let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
    assert!(running.readiness().is_every_plugin_ready());

    // 让具名探活进入慢探测窗口，再触发主库故障。
    sleep(PRIMARY_INTERVAL * 2).await;
    primary_healthy.store(false, Ordering::SeqCst);

    let degrade_elapsed = wait_for_readiness(&running, false, fast_bound).await;
    assert!(
        degrade_elapsed < fast_bound,
        "primary readiness degrade took {degrade_elapsed:?}, blocked by stalled named pool"
    );

    // 具名池仍然卡住时，主库恢复也应立即切回就绪。
    primary_healthy.store(true, Ordering::SeqCst);
    let recover_elapsed = wait_for_readiness(&running, true, fast_bound).await;
    assert!(
        recover_elapsed < fast_bound,
        "primary readiness recovery took {recover_elapsed:?}"
    );

    let shutdown_started = Instant::now();
    running.shutdown().await.unwrap();
    assert!(
        shutdown_started.elapsed() < fast_bound,
        "shutdown should cancel stalled named probe promptly"
    );
}

#[tokio::test]
async fn close_budget_covers_release_without_exhausting_the_shutdown_window() {
    use crate::proptest_support::Rng;
    use crate::seaorm::close_budget;
    use kxed_core::plugin::PluginStop;
    use std::sync::OnceLock;

    struct Capture(Arc<OnceLock<PluginStop>>);

    impl Plugin for Capture {
        async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
            assert!(self.0.set(ctx).is_ok());
            Ok(())
        }
    }

    let mut rng = Rng::new(0xdec5_0033);
    for seconds in [1, 2, 3, 4, 8, 30, 90] {
        let slot = Arc::new(OnceLock::new());
        let mut app = PluginHarness::new()
            .plugin(Capture(slot.clone()))
            .shutdown_timeout(Duration::from_secs(seconds))
            .boot()
            .await
            .unwrap();
        app.shutdown().await.unwrap();
        let stop = slot.get().unwrap();
        assert!(!stop.remaining().is_zero());
        for _ in 0..32 {
            let release = Duration::from_millis(rng.range(0, 5000) as u64);
            let available = || {
                let left = stop.remaining();
                left - (left / 4).min(Duration::from_secs(1))
            };
            let upper = available().min(Duration::from_millis(2250));
            let budget = close_budget(stop, release);
            let lower = available()
                .min(release + Duration::from_millis(250))
                .min(Duration::from_millis(2250));
            assert!(
                (lower..=upper).contains(&budget),
                "{seconds}s {release:?} -> {budget:?} expected {lower:?}..={upper:?}"
            );
        }
    }
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn closing_primary_never_waits_for_a_named_lease_to_return() {
    use crate::seaorm::{AppCtxDatabase, SeaOrmPlugin};

    for seconds in [2, 5, 13] {
        for hold_primary in [false, true] {
            let mut running = PluginHarness::new()
                .config_override("database.url", "sqlite::memory:")
                .config_override("database.connections.analytics.url", "sqlite::memory:")
                .shutdown_timeout(Duration::from_secs(seconds))
                .plugin(SeaOrmPlugin::new())
                .boot()
                .await
                .unwrap();
            let main = running.app().db().unwrap();
            let analytics = running.app().db_of("analytics").unwrap();
            let primary = main.get_sqlite_connection_pool();
            let named = analytics.get_sqlite_connection_pool();
            let held = named.acquire().await.unwrap();
            let active = if hold_primary {
                Some(primary.acquire().await.unwrap())
            } else {
                None
            };
            assert!(!primary.is_closed() && !named.is_closed());
            let (result, concurrent) = tokio::join!(running.shutdown(), async {
                tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, named.close_event())
                    .await
                    .unwrap();
                tokio::task::yield_now().await;
                let started = primary.is_closed();
                drop((held, active));
                started
            });
            result.unwrap();
            assert!(
                concurrent,
                "具名连接归还前主池尚未关闭入口，预算为 {seconds} 秒"
            );
            assert!(primary.is_closed() && named.is_closed());
        }
    }
}

#[cfg(all(feature = "seaorm-sqlite", feature = "seaorm-migration"))]
mod auto_migrate_role_tests {
    use crate::seaorm::{
        AppCtxDatabase, MigrationLock, NamedMigrations, SeaOrmMigrations, SeaOrmPlugin,
    };
    use kxed_core::ProcessRole;
    use kxed_core::testing::PluginHarness;
    use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};
    use sea_orm_migration::async_trait::async_trait;
    use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};

    struct PrimaryMigrator;
    struct CreateOrders;

    impl MigrationName for CreateOrders {
        fn name(&self) -> &str {
            "m20261222_000101_create_orders"
        }
    }

    #[async_trait]
    impl MigrationTrait for CreateOrders {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            manager
                .get_connection()
                .execute_unprepared("CREATE TABLE orders (id INTEGER NOT NULL PRIMARY KEY)")
                .await
                .map(drop)
        }
    }

    #[async_trait]
    impl MigratorTrait for PrimaryMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(CreateOrders)]
        }
    }

    struct NamedMigrator;
    struct CreateReports;

    impl MigrationName for CreateReports {
        fn name(&self) -> &str {
            "m20261222_000102_create_reports"
        }
    }

    #[async_trait]
    impl MigrationTrait for CreateReports {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            manager
                .get_connection()
                .execute_unprepared("CREATE TABLE reports (id INTEGER NOT NULL PRIMARY KEY)")
                .await
                .map(drop)
        }
    }

    #[async_trait]
    impl MigratorTrait for NamedMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(CreateReports)]
        }
    }

    fn sqlite_file(dir: &tempfile::TempDir, name: &str) -> String {
        format!("sqlite://{}?mode=rwc", dir.path().join(name).display())
    }

    async fn table_exists(db: &DatabaseConnection, table: &str) -> bool {
        let stmt = Statement::from_sql_and_values(
            db.get_database_backend(),
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
            [table.into()],
        );
        let row = db.query_one_raw(stmt).await.unwrap().unwrap();
        row.try_get_by_index::<i64>(0).unwrap() > 0
    }

    async fn boot_with(
        dir: &tempfile::TempDir,
        auto_migrate: &str,
        role: ProcessRole,
    ) -> kxed_core::testing::RunningPluginHarness {
        let main_url = sqlite_file(dir, "main.sqlite");
        let named_url = sqlite_file(dir, "analytics.sqlite");
        let plugin = SeaOrmPlugin::new()
            .migrate::<PrimaryMigrator>(MigrationLock::new("kxed.test.primary"))
            .migrate_of::<NamedMigrator>("analytics", MigrationLock::new("kxed.test.named"));
        PluginHarness::new()
            .state(role)
            .config_override("database.url", main_url)
            .config_override("database.auto_migrate", auto_migrate)
            .config_override("database.connections.analytics.url", named_url)
            .plugin(plugin)
            .boot()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn auto_migrate_policy_respects_process_role_for_primary_and_named_dbs() {
        let cases = [
            ("all", ProcessRole::All, true),
            ("all", ProcessRole::Web, true),
            ("all", ProcessRole::Worker, true),
            ("worker_only", ProcessRole::All, true),
            ("worker_only", ProcessRole::Web, false),
            ("worker_only", ProcessRole::Worker, true),
            ("off", ProcessRole::All, false),
            ("off", ProcessRole::Web, false),
            ("off", ProcessRole::Worker, false),
        ];

        for (mode, role, expected_migrated) in cases {
            let dir = tempfile::tempdir().unwrap();
            let mut running = boot_with(&dir, mode, role).await;
            let main_db = running.app().db().unwrap();
            let named_db = running.app().db_of("analytics").unwrap();

            assert_eq!(
                table_exists(&main_db, "orders").await,
                expected_migrated,
                "primary migration mismatch for mode={mode} role={role}"
            );
            assert_eq!(
                table_exists(&named_db, "reports").await,
                expected_migrated,
                "named migration mismatch for mode={mode} role={role}"
            );

            // 跳过启动迁移后，SeaOrmMigrations 与 NamedMigrations 仍正常发布，migrate up 不受影响。
            let primary_ops = running.app().require_state::<SeaOrmMigrations>().unwrap();
            let named_ops = running
                .app()
                .require_state::<NamedMigrations>()
                .unwrap()
                .get("analytics")
                .unwrap();
            if !expected_migrated {
                assert_eq!(primary_ops.pending().await.unwrap().len(), 1);
                assert_eq!(named_ops.pending().await.unwrap().len(), 1);

                let applied_primary = primary_ops.up(None).await.unwrap();
                let applied_named = named_ops.up(None).await.unwrap();
                assert_eq!(applied_primary, vec!["m20261222_000101_create_orders"]);
                assert_eq!(applied_named, vec!["m20261222_000102_create_reports"]);
                assert!(table_exists(&main_db, "orders").await);
                assert!(table_exists(&named_db, "reports").await);
            } else {
                assert!(primary_ops.pending().await.unwrap().is_empty());
                assert!(named_ops.pending().await.unwrap().is_empty());
            }

            running.shutdown().await.unwrap();
        }
    }
}
