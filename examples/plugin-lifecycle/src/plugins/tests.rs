use super::*;
use kxed::plugin::LifecyclePhase;
use kxed::testing::{PluginHarness, RunningPluginHarness};

fn block_on(test: impl std::future::Future<Output = ()>) {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(test);
}

async fn boot() -> RunningPluginHarness {
    PluginHarness::new()
        .plugin(StatePlugin)
        .plugin(AuditPlugin)
        .plugin(WorkPlugin)
        .boot()
        .await
        .unwrap()
}

/// work 跑在独立 task 上，满载时的调度延迟没有上界，只能轮询条件。
async fn wait_for(
    state: &LifecycleState,
    what: &str,
    done: impl Fn(&StatusSnapshot) -> bool,
) -> StatusSnapshot {
    let deadline = kxed::tokio::time::Instant::now() + kxed::testing::EVENT_LIMIT;
    loop {
        let snapshot = state.snapshot();
        if done(&snapshot) {
            return snapshot;
        }
        assert!(
            kxed::tokio::time::Instant::now() < deadline,
            "{what} within EVENT_LIMIT"
        );
        kxed::tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[test]
fn harness_observes_lifecycle_work_and_reverse_shutdown() {
    block_on(harness_behavior());
}

async fn harness_behavior() {
    let mut running = boot().await;

    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);
    assert!(running.readiness().is_ready());
    assert!(running.status::<WorkPlugin>().unwrap().ready);

    let state = running.require_state::<LifecycleState>().unwrap();
    let work = running.require_state::<WorkControl>().unwrap();
    assert!(matches!(
        work.submit(state.clone(), 1),
        WorkAdmission::Accepted(1)
    ));
    let snapshot = wait_for(&state, "work finishes", |s| {
        s.work_completed == 1 && s.active_work == 0
    })
    .await;
    assert_eq!(snapshot.work_started, 1);

    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(
        state.snapshot().lifecycle,
        [
            "state:build",
            "audit:build",
            "work:build",
            "state:start",
            "audit:start",
            "work:start",
            "state:ready",
            "audit:ready",
            "work:ready",
            "work:drain",
            "audit:drain",
            "state:drain",
            "work:shutdown",
            "audit:shutdown",
            "state:shutdown",
        ]
    );
}

#[test]
fn in_flight_work_stops_on_the_stop_token_within_the_shutdown_budget() {
    block_on(stop_behavior());
}

async fn stop_behavior() {
    let mut running = boot().await;
    let state = running.require_state::<LifecycleState>().unwrap();
    let work = running.require_state::<WorkControl>().unwrap();
    assert!(matches!(
        work.submit(state.clone(), 60_000),
        WorkAdmission::Accepted(1)
    ));
    wait_for(&state, "work starts", |s| s.active_work == 1).await;

    running.shutdown().await.unwrap();
    let snapshot = state.snapshot();
    assert_eq!(
        (
            snapshot.work_completed,
            snapshot.work_cancelled,
            snapshot.active_work
        ),
        (0, 1, 0)
    );
}
