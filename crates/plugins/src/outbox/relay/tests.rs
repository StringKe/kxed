use super::{
    ManagedRoundOutcome, StopBudget, StopGate, run_managed_relay_loop, surrender_with_deadline,
};
use crate::outbox::{BackoffSchedule, OutboxRelayPolicy};
use kxed_core::plugin::{BackgroundDrain, PluginStopSignal};
use kxed_core::testing::EVENT_LIMIT;
use kxed_utils::log_gate::LogWindow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const QUIET_PAUSE: Duration = Duration::from_millis(60);
const POLL_STEP: Duration = Duration::from_millis(5);

fn test_policy() -> OutboxRelayPolicy {
    OutboxRelayPolicy::new(
        Duration::from_millis(20),
        10,
        5,
        Duration::from_millis(200),
        BackoffSchedule::new(Duration::from_millis(20), Duration::from_millis(80)),
    )
}

#[test]
fn stop_budget_clamps_release_to_round() {
    let now = Instant::now();
    let later = now + Duration::from_secs(5);
    let budget = StopBudget::new(later, now);
    assert_eq!(budget.round(), later);
    assert_eq!(budget.release(), later);
}

#[tokio::test]
async fn managed_loop_continues_immediately_when_busy_and_interrupts_on_stop() {
    let (signal, stop) = PluginStopSignal::new();
    let drain = BackgroundDrain::new();
    let gate = Arc::new(StopGate::new());
    let log = LogWindow::default_window();
    let rounds = Arc::new(AtomicUsize::new(0));
    let interrupted = Arc::new(AtomicUsize::new(0));

    let stop_for_task = stop.clone();
    let drain_for_task = drain.clone();
    let gate_for_task = Arc::clone(&gate);
    let rounds_for_task = Arc::clone(&rounds);
    let interrupted_for_task = Arc::clone(&interrupted);

    let handle = tokio::spawn(async move {
        run_managed_relay_loop(
            "test",
            test_policy(),
            &stop_for_task,
            &drain_for_task,
            &gate_for_task,
            &log,
            |started| started,
            |_| {
                let count = rounds_for_task.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    if count == 0 {
                        Ok::<_, &'static str>(ManagedRoundOutcome::Busy)
                    } else {
                        std::future::pending::<Result<ManagedRoundOutcome, &'static str>>().await
                    }
                })
            },
            |_| {},
            |_| {
                let interrupted = Arc::clone(&interrupted_for_task);
                async move {
                    interrupted.fetch_add(1, Ordering::SeqCst);
                }
            },
            std::future::pending::<()>,
        )
        .await;
    });

    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rounds.load(Ordering::SeqCst), 2);
    let now = Instant::now();
    gate.stop_by(
        now + Duration::from_millis(10),
        now + Duration::from_millis(30),
    );
    assert!(gate.is_stopping());
    signal.cancel();

    handle.await.expect("managed relay task finishes");
    assert_eq!(interrupted.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn surrender_with_deadline_returns_when_deadline_elapses() {
    const RELEASE_DEADLINE: Duration = Duration::from_millis(15);
    const MAX_ELAPSED: Duration = Duration::from_millis(200);
    let log = LogWindow::default_window();
    let started = Instant::now();
    surrender_with_deadline(
        std::future::pending::<Result<(), &'static str>>(),
        tokio::time::sleep(RELEASE_DEADLINE),
        &log,
        "test",
    )
    .await;
    assert!(started.elapsed() < MAX_ELAPSED);
}

#[tokio::test]
async fn cancelled_round_releases_capacity_before_surrender() {
    use crate::proptest_support::Rng;
    use std::cell::Cell;
    use tokio::sync::{Notify, Semaphore};

    let mut rng = Rng::new(0x7a34_c568);
    for _ in 0..48 {
        let capacity = rng.range(1, 8);
        let held = rng.range(1, capacity) as u32;
        let cancel_after = rng.range(0, 6);
        let pool = Semaphore::new(capacity);
        let wake = Arc::new(Notify::new());
        let cancel = Notify::new();
        let completed = Cell::new(0);
        let surrendered = Cell::new(0);
        super::run_relay_loop(
            test_policy().poll_interval,
            Arc::clone(&wake),
            cancel.notified(),
            || async {
                let _lease = pool.acquire_many(held).await.unwrap();
                if completed.get() == cancel_after {
                    cancel.notify_one();
                    std::future::pending::<()>().await;
                }
                completed.set(completed.get() + 1);
                wake.notify_one();
            },
            || async {
                let _all = pool
                    .try_acquire_many(capacity as u32)
                    .unwrap_or_else(|err| {
                        panic!("capacity={capacity} held={held} after={cancel_after}: {err}")
                    });
                surrendered.set(surrendered.get() + 1);
            },
        )
        .await;
        assert_eq!((completed.get(), surrendered.get()), (cancel_after, 1));
    }
}

#[tokio::test]
async fn managed_loop_pauses_tracks_in_flight_and_resumes_on_background_drain() {
    let (signal, stop) = PluginStopSignal::new();
    let drain = BackgroundDrain::new();
    let gate = Arc::new(StopGate::new());
    let log = LogWindow::default_window();
    let wake = Arc::new(Notify::new());
    let rounds = Arc::new(AtomicUsize::new(0));
    let in_flight_inside = Arc::new(AtomicUsize::new(0));

    let handle = tokio::spawn({
        let stop = stop.clone();
        let drain = drain.clone();
        let gate = Arc::clone(&gate);
        let wake = Arc::clone(&wake);
        let rounds = Arc::clone(&rounds);
        let in_flight_inside = Arc::clone(&in_flight_inside);
        async move {
            let drain_in_round = drain.clone();
            run_managed_relay_loop(
                "test-drain",
                OutboxRelayPolicy::new(
                    Duration::from_secs(30),
                    10,
                    5,
                    Duration::from_millis(200),
                    BackoffSchedule::new(Duration::from_millis(20), Duration::from_millis(80)),
                ),
                &stop,
                &drain,
                &gate,
                &log,
                |started| started,
                |_| {
                    let rounds = Arc::clone(&rounds);
                    let in_flight_inside = Arc::clone(&in_flight_inside);
                    let drain = drain_in_round.clone();
                    Box::pin(async move {
                        in_flight_inside.store(drain.in_flight(), Ordering::SeqCst);
                        rounds.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, &'static str>(ManagedRoundOutcome::Idle)
                    })
                },
                |_| {},
                |_| async {},
                || wake.notified(),
            )
            .await;
        }
    });

    tokio::time::timeout(EVENT_LIMIT, async {
        while rounds.load(Ordering::SeqCst) < 1 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("first round should run");
    assert_eq!(in_flight_inside.load(Ordering::SeqCst), 1);
    tokio::time::timeout(EVENT_LIMIT, async {
        while drain.in_flight() != 0 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("in_flight must return to 0 while idle");

    drain.begin_drain();
    wake.notify_one();
    tokio::time::sleep(QUIET_PAUSE).await;
    assert_eq!(
        rounds.load(Ordering::SeqCst),
        1,
        "draining loop must not start a new round even when woken"
    );

    assert!(drain.cancel_drain());
    tokio::time::timeout(EVENT_LIMIT, async {
        while rounds.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(POLL_STEP).await;
        }
    })
    .await
    .expect("resumed loop must run next round immediately");

    signal.cancel();
    tokio::time::timeout(EVENT_LIMIT, handle)
        .await
        .expect("managed loop must stop cleanly")
        .unwrap();
    assert_eq!(drain.in_flight(), 0);
}
