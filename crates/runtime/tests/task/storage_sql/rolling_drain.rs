use super::service_support::{EVENT_LIMIT, settings, settled, until};
use super::support::DatabaseFixture;
use kxed_core::plugin::AppState;
use kxed_core::{AppCtxAccess as _, AppErr};
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{
    NormalTask, RetryPolicy, TaskCtx, TaskMode, TaskOutcome, TaskService, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

#[derive(Default)]
struct RollingProbe {
    stage2_reached: Notify,
    stage2_flag: AtomicBool,
    runs: Mutex<Vec<(u8, u32, Option<u32>)>>,
    saw_cancel_on_drain: AtomicBool,
    cancelled_saw_draining: AtomicBool,
    cancel_entered: Notify,
    cancel_entered_flag: AtomicBool,
    lease_wait: Notify,
    lease_started: Notify,
    lease_started_flag: AtomicBool,
    lease_err_code: Mutex<Option<String>>,
    yield_runs: AtomicUsize,
    yield_attempts: Mutex<Vec<u32>>,
}

struct ProbeHandle(Arc<RollingProbe>);

struct InstanceTag(u8);

#[derive(Clone, Serialize, Deserialize)]
struct LongRollingJob;

impl TaskSpec for LongRollingJob {
    type Output = u32;
    type Error = AppErr;
    const KEY: u64 = 44_901;
    const NAME: &'static str = "test.rolling-drain.long-job";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for LongRollingJob {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, AppErr> {
        let probe = &ctx.require_state::<ProbeHandle>()?.0;
        let tag = ctx.require_state::<InstanceTag>()?.0;
        let resumed = ctx.last_checkpoint::<u32>()?;
        probe
            .runs
            .lock()
            .unwrap()
            .push((tag, ctx.attempt(), resumed));
        let mut stage = resumed.unwrap_or(0);
        if stage < 2 {
            stage = 2;
            ctx.checkpoint(&stage).await?;
            probe.stage2_flag.store(true, Ordering::Release);
            probe.stage2_reached.notify_waiters();
            ctx.drain_token().cancelled().await;
            if ctx.is_cancelled() {
                probe.saw_cancel_on_drain.store(true, Ordering::Release);
            }
            assert!(ctx.is_draining());
            return Err(ctx.yield_for_handoff(&stage).await);
        }
        Ok(stage + 2)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct CancelVsDrainJob;

impl TaskSpec for CancelVsDrainJob {
    type Output = ();
    type Error = AppErr;
    const KEY: u64 = 44_902;
    const NAME: &'static str = "test.rolling-drain.cancel-vs-drain";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for CancelVsDrainJob {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let probe = &ctx.require_state::<ProbeHandle>()?.0;
        probe.cancel_entered_flag.store(true, Ordering::Release);
        probe.cancel_entered.notify_waiters();
        let drain = ctx.drain_token();
        tokio::select! {
            _ = ctx.cancelled() => {
                if ctx.is_draining() {
                    probe.cancelled_saw_draining.store(true, Ordering::Release);
                }
                Ok(())
            }
            _ = drain.cancelled() => {
                probe.cancelled_saw_draining.store(true, Ordering::Release);
                Err(ctx.yield_for_handoff(&1u32).await)
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct LeaseLostYieldJob;

impl TaskSpec for LeaseLostYieldJob {
    type Output = ();
    type Error = AppErr;
    const KEY: u64 = 44_903;
    const NAME: &'static str = "test.rolling-drain.lease-lost-yield";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for LeaseLostYieldJob {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let probe = &ctx.require_state::<ProbeHandle>()?.0;
        probe.lease_started_flag.store(true, Ordering::Release);
        probe.lease_started.notify_waiters();
        probe.lease_wait.notified().await;
        let err = ctx.yield_for_handoff(&99u32).await;
        *probe.lease_err_code.lock().unwrap() = err.code().map(str::to_owned);
        Err(err)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct AlwaysYieldJob;

impl TaskSpec for AlwaysYieldJob {
    type Output = ();
    type Error = AppErr;
    const KEY: u64 = 44_904;
    const NAME: &'static str = "test.rolling-drain.always-yield";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for AlwaysYieldJob {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let probe = &ctx.require_state::<ProbeHandle>()?.0;
        let step = probe.yield_runs.fetch_add(1, Ordering::AcqRel) as u32 + 1;
        probe.yield_attempts.lock().unwrap().push(ctx.attempt());
        Err(ctx.yield_for_handoff(&step).await)
    }
}

async fn start_instance(
    store: Arc<dyn TaskStore>,
    probe: Arc<RollingProbe>,
    tag: u8,
) -> TaskService {
    let mut cfg = settings();
    cfg.storage_lease_duration = Duration::from_secs(30);
    cfg.storage_poll_interval = Some(Duration::from_millis(50));
    let state = AppState::default();
    state.insert("test", ProbeHandle(probe)).unwrap();
    state.insert("test", InstanceTag(tag)).unwrap();
    let service = TaskService::with_storage(cfg, state, store).await.unwrap();
    service.register_normal::<LongRollingJob>().unwrap();
    service.register_normal::<CancelVsDrainJob>().unwrap();
    service.register_normal::<LeaseLostYieldJob>().unwrap();
    service.register_normal::<AlwaysYieldJob>().unwrap();
    service
}

const FAST_HANDOFF_BOUND: Duration = Duration::from_secs(2);
const SCHEDULER_IDLE_WAIT_BOUND: Duration = Duration::from_secs(3);

#[tokio::test]
async fn dual_instance_yield_for_handoff_resumes_in_subsecond_without_consuming_attempt() {
    let fixture = DatabaseFixture::new().await;
    let store: Arc<dyn TaskStore> = Arc::new(fixture.store.clone());
    let probe = Arc::new(RollingProbe::default());

    let inst_a = start_instance(store.clone(), probe.clone(), 1).await;
    let handle = inst_a
        .submit(LongRollingJob)
        .max_result(256)
        .retry(RetryPolicy::none())
        .await
        .unwrap();

    until(|| probe.stage2_flag.load(Ordering::Acquire)).await;
    let inst_b = start_instance(store.clone(), probe.clone(), 2).await;

    let handoff_started = Instant::now();
    let drain_status = inst_a.begin_task_drain();
    assert!(drain_status.draining);
    assert!(drain_status.in_flight > 0);
    assert!(inst_a.is_task_draining());

    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("handoff must settle quickly")
        .unwrap();
    let elapsed = handoff_started.elapsed();
    assert!(
        elapsed < FAST_HANDOFF_BOUND,
        "expected sub-2s handoff (well below 30s lease), took {elapsed:?}"
    );
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(4));
    assert!(!probe.saw_cancel_on_drain.load(Ordering::Acquire));

    let runs = probe.runs.lock().unwrap().clone();
    assert_eq!(runs, vec![(1, 0, None), (2, 0, Some(2))]);
    until(|| inst_a.in_flight_tasks() == 0).await;
    let metrics = inst_a.render_metrics();
    assert!(
        metrics.contains("kxed_task_handoff_total{outcome=\"released\"} 1"),
        "expected handoff metric:\n{metrics}"
    );

    inst_a.shutdown().await.unwrap();
    inst_b.shutdown().await.unwrap();
}

#[tokio::test]
async fn business_cancel_does_not_trigger_drain_signal_and_settles_cancelled() {
    let fixture = DatabaseFixture::new().await;
    let store: Arc<dyn TaskStore> = Arc::new(fixture.store.clone());
    let probe = Arc::new(RollingProbe::default());
    let inst = start_instance(store, probe.clone(), 1).await;

    let handle = inst.submit(CancelVsDrainJob).max_result(256).await.unwrap();
    until(|| probe.cancel_entered_flag.load(Ordering::Acquire)).await;

    handle.cancel().await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Cancelled);
    assert!(!probe.cancelled_saw_draining.load(Ordering::Acquire));
    assert!(!inst.is_task_draining());

    inst.shutdown().await.unwrap();
}

#[tokio::test]
async fn yield_for_handoff_after_lease_loss_returns_task_lease_lost() {
    let fixture = DatabaseFixture::new().await;
    let store: Arc<dyn TaskStore> = Arc::new(fixture.store.clone());
    let probe = Arc::new(RollingProbe::default());
    let inst = start_instance(store.clone(), probe.clone(), 1).await;

    let handle = inst
        .submit(LeaseLostYieldJob)
        .max_result(256)
        .retry(RetryPolicy::none())
        .await
        .unwrap();
    until(|| probe.lease_started_flag.load(Ordering::Acquire)).await;

    // 外部释放租约模拟失租，随后通知任务调用 yield_for_handoff。
    let snapshot = store
        .inspect(handle.id())
        .await
        .unwrap()
        .found()
        .expect("task exists");
    let lease = snapshot.lease.expect("task holds lease");
    assert!(store.release(lease).await.unwrap());
    inst.begin_task_drain();
    probe.lease_wait.notify_waiters();

    until(|| probe.lease_err_code.lock().unwrap().is_some()).await;
    assert_eq!(
        probe.lease_err_code.lock().unwrap().as_deref(),
        Some("task_lease_lost")
    );
    inst.shutdown().await.unwrap();
}

#[tokio::test]
async fn consecutive_yield_for_handoff_hitting_max_handoffs_falls_back_to_retry_policy() {
    let fixture = DatabaseFixture::new().await;
    let store: Arc<dyn TaskStore> = Arc::new(fixture.store.clone());
    let probe = Arc::new(RollingProbe::default());
    let inst = start_instance(store, probe.clone(), 1).await;

    let handle = inst
        .submit(AlwaysYieldJob)
        .max_result(256)
        .retry(RetryPolicy::none())
        .await
        .unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("exhausted handoffs must fall back to RetryPolicy and settle")
        .unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Failed(_)),
        "expected Failed after MAX_HANDOFFS exhausted under RetryPolicy::none, got {outcome:?}"
    );
    let attempts = probe.yield_attempts.lock().unwrap().clone();
    assert_eq!(attempts.len(), 9, "8 handoffs + 1 exhausted run");
    assert!(
        attempts.iter().all(|attempt| *attempt == 0),
        "handoffs must not increment business attempt: {attempts:?}"
    );
    let metrics = inst.render_metrics();
    assert!(
        metrics.contains("kxed_task_handoff_total{outcome=\"released\"} 8"),
        "{metrics}"
    );
    assert!(
        metrics.contains("kxed_task_handoff_total{outcome=\"exhausted\"} 1"),
        "{metrics}"
    );
    inst.shutdown().await.unwrap();
}

#[test]
fn paused_scheduler_does_not_spin_past_announce_interval() {
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .expect("build paused runtime");
        rt.block_on(async {
            let service = TaskService::new(settings()).unwrap();
            // 先让调度器启动并初始化 next_announce = t0 + 30s，再暂停并跨过该时刻。
            tokio::task::yield_now().await;
            service.begin_task_drain();
            tokio::time::advance(Duration::from_secs(35)).await;
            // 若调度器未空转，虚拟时钟会自动推进 1s 并迅速完成；若计时器空转，auto-advance 将无法前进。
            tokio::time::sleep(Duration::from_secs(1)).await;
            let _ = done_tx.send(());
            service.shutdown().await.unwrap();
        });
    });

    done_rx
        .recv_timeout(SCHEDULER_IDLE_WAIT_BOUND)
        .expect("scheduler spun instead of sleeping during task drain pause");
    handle
        .join()
        .expect("paused scheduler test thread panicked");
}

#[derive(Clone, Serialize, Deserialize)]
struct PausedCronTickJob;

impl TaskSpec for PausedCronTickJob {
    type Output = ();
    type Error = AppErr;
    const KEY: u64 = 44_905;
    const NAME: &'static str = "test.rolling-drain.paused-cron-tick";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for PausedCronTickJob {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.require_state::<CronTickCounter>()?
            .0
            .fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

struct CronTickCounter(Arc<AtomicUsize>);

#[test]
fn paused_scheduler_with_active_cron_does_not_spin_and_catches_up_on_resume() {
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .expect("build paused runtime");
        rt.block_on(async {
            let counter = Arc::new(AtomicUsize::new(0));
            let state = AppState::default();
            state
                .insert("test", CronTickCounter(counter.clone()))
                .unwrap();
            let service = TaskService::with_app_state(settings(), state).unwrap();
            service.register_normal::<PausedCronTickJob>().unwrap();
            let schedule = kxed_runtime::task::CronSchedule::parse("* * * * * *").unwrap();
            service
                .schedule_cron(schedule, PausedCronTickJob)
                .await
                .unwrap();

            tokio::task::yield_now().await;
            service.begin_task_drain();
            tokio::time::advance(Duration::from_secs(35)).await;
            // 暂停期间即使已跨过 fence 心跳、next_announce 与 Cron 到期时刻，调度器仍保持空闲不空转。
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(
                counter.load(Ordering::Acquire),
                0,
                "paused cron must not fire while draining"
            );

            let (resumed, status) = service.resume_task_drain();
            assert!(resumed);
            assert!(!status.draining);

            // 恢复后按原 misfire 语义补跑到期计划。
            for _ in 0..20 {
                if counter.load(Ordering::Acquire) > 0 {
                    break;
                }
                tokio::time::advance(Duration::from_millis(50)).await;
                tokio::task::yield_now().await;
            }
            assert!(
                counter.load(Ordering::Acquire) >= 1,
                "cron should resume and fire after drain pause is lifted"
            );

            let _ = done_tx.send(());
            service.shutdown().await.unwrap();
        });
    });

    done_rx
        .recv_timeout(SCHEDULER_IDLE_WAIT_BOUND)
        .expect("scheduler with active cron spun during pause or failed to resume");
    handle.join().expect("cron pause test thread panicked");
}

#[tokio::test]
async fn shutdown_drain_locks_resume_against_concurrent_callers() {
    let service = TaskService::new(settings()).unwrap();
    service.begin_task_drain();
    let (resumed, status) = service.resume_task_drain();
    assert!(resumed);
    assert!(!status.draining);

    service.begin_shutdown_drain();
    assert!(service.is_task_draining());

    let mut tasks = Vec::new();
    for _ in 0..8 {
        let svc = service.clone();
        tasks.push(tokio::spawn(async move {
            for _ in 0..32 {
                let (resumed, status) = svc.resume_task_drain();
                assert!(!resumed, "resume must stay rejected after shutdown drain");
                assert!(status.draining);
            }
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert!(service.is_task_draining());
    service.shutdown().await.unwrap();
}
