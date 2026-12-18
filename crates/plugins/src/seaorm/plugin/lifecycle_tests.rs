use super::run_primary_health_loop;
use crate::seaorm::pool::health::ProbeError;
use kxed_core::plugin::{Plugin, PluginResult, PluginRun};
use kxed_core::testing::{geometric_midpoint, PluginHarness};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
