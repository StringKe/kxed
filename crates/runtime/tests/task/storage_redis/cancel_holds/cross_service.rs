//! 双独立 TaskService 实例（无共享本机信号）跨实例取消对照，验证互斥键与全局并发 1 均在旧处理器退出后才运行新任务。

use crate::support::Fixture;
use kxed_core::AppCtxAccess;
use kxed_core::plugin::AppState;
use kxed_core::testing::{EVENT_LIMIT, STORAGE_SETTLE};
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{
    NormalTask, TaskCtx, TaskMode, TaskService, TaskSettings, TaskSpec, TaskStatus,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

struct SharedState {
    old_started: Notify,
    release_old: Notify,
    effect: AtomicU64,
    old_dropped: AtomicBool,
    old_overwrote_new: AtomicBool,
    drop_before_new: AtomicBool,
    cancel_mode: bool,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CrossGate<const CAP: bool> {
    first: bool,
}

impl<const CAP: bool> TaskSpec for CrossGate<CAP> {
    type Output = ();
    type Error = String;
    const KEY: u64 = 320911;
    const NAME: &'static str = "redis.cancel.cross_gate";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 512;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
    const GLOBAL_CONCURRENCY: Option<u32> = if CAP { Some(1) } else { None };
}

struct DropMark(Arc<SharedState>);

impl Drop for DropMark {
    fn drop(&mut self) {
        self.0.old_dropped.store(true, Ordering::Release);
    }
}

impl<const CAP: bool> NormalTask for CrossGate<CAP> {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        let state = ctx
            .state::<Arc<SharedState>>()
            .expect("shared state")
            .as_ref()
            .clone();
        if self.first {
            let _drop = DropMark(state.clone());
            state.effect.store(0, Ordering::Release);
            state.old_started.notify_waiters();
            if state.cancel_mode {
                loop {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    if ctx.is_cancelled() {
                        return Ok(());
                    }
                    if state.effect.load(Ordering::Acquire) == 2 {
                        state.effect.store(1, Ordering::Release);
                        state.old_overwrote_new.store(true, Ordering::Release);
                    }
                }
            } else {
                state.release_old.notified().await;
            }
        } else {
            let dropped = state.old_dropped.load(Ordering::Acquire);
            state.drop_before_new.store(dropped, Ordering::Release);
            state.effect.store(2, Ordering::Release);
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        Ok(())
    }
}

async fn run_cross_service_case<const CAP: bool>(cancel_mode: bool) {
    let fixture = Fixture::new().await;
    let store_a: Arc<dyn TaskStore> = Arc::new(fixture.store.clone());
    let store_b: Arc<dyn TaskStore> = Arc::new(fixture.reconnect().await);
    let state = Arc::new(SharedState {
        old_started: Notify::new(),
        release_old: Notify::new(),
        effect: AtomicU64::new(0),
        old_dropped: AtomicBool::new(false),
        old_overwrote_new: AtomicBool::new(false),
        drop_before_new: AtomicBool::new(false),
        cancel_mode,
    });
    let mut settings = TaskSettings::default();
    settings.concurrency = 1;
    settings.map_per_root_in_flight = 1;
    settings.storage_lease_duration = Duration::from_millis(1500);
    settings.storage_poll_interval = Some(Duration::from_millis(20));

    let app_a = AppState::default();
    app_a.insert("test", state.clone()).unwrap();
    let service_a = TaskService::with_storage(settings.clone(), app_a, store_a)
        .await
        .unwrap();
    service_a.register_normal::<CrossGate<CAP>>().unwrap();

    let app_b = AppState::default();
    app_b.insert("test", state.clone()).unwrap();
    let service_b = TaskService::with_storage(settings, app_b, store_b)
        .await
        .unwrap();
    service_b.register_normal::<CrossGate<CAP>>().unwrap();

    let started = state.old_started.notified();
    tokio::pin!(started);
    started.as_mut().enable();
    let first = if CAP {
        service_a
            .submit(CrossGate::<CAP> { first: true })
            .await
            .unwrap()
    } else {
        service_a
            .submit(CrossGate::<CAP> { first: true })
            .exclusive_or_queue("cross-gate-key")
            .await
            .unwrap()
    };
    tokio::time::timeout(EVENT_LIMIT, started).await.unwrap();

    let second = if CAP {
        service_b
            .submit(CrossGate::<CAP> { first: false })
            .await
            .unwrap()
    } else {
        service_b
            .submit(CrossGate::<CAP> { first: false })
            .exclusive_or_queue("cross-gate-key")
            .await
            .unwrap()
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        service_b.inspect_any(second.id()).await.unwrap().status,
        TaskStatus::Queued
    );

    if cancel_mode {
        service_b.cancel_any(first.id()).await.unwrap();
        assert_eq!(
            service_b.inspect_any(first.id()).await.unwrap().status,
            TaskStatus::Cancelled
        );
    } else {
        state.release_old.notify_waiters();
    }

    tokio::time::timeout(STORAGE_SETTLE, second.output())
        .await
        .unwrap()
        .unwrap();
    assert!(state.drop_before_new.load(Ordering::Acquire));
    assert!(!state.old_overwrote_new.load(Ordering::Acquire));
    assert_eq!(state.effect.load(Ordering::Acquire), 2);
    service_a.shutdown().await.unwrap();
    service_b.shutdown().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cross_service_cancel_never_overlaps_old_and_new_handlers() {
    Box::pin(run_cross_service_case::<false>(true)).await;
    Box::pin(run_cross_service_case::<false>(false)).await;
    Box::pin(run_cross_service_case::<true>(true)).await;
    Box::pin(run_cross_service_case::<true>(false)).await;
}
