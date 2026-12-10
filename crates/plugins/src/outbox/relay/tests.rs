use super::{
    run_managed_relay_loop, surrender_with_deadline, ManagedRoundOutcome, StopBudget, StopGate,
};
use crate::outbox::{BackoffSchedule, OutboxRelayPolicy};
use kxed_core::plugin::PluginStopSignal;
use kxed_utils::log_gate::LogWindow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    let gate = Arc::new(StopGate::new());
    let log = LogWindow::default_window();
    let rounds = Arc::new(AtomicUsize::new(0));
    let interrupted = Arc::new(AtomicUsize::new(0));

    let stop_for_task = stop.clone();
    let gate_for_task = Arc::clone(&gate);
    let rounds_for_task = Arc::clone(&rounds);
    let interrupted_for_task = Arc::clone(&interrupted);

    let handle = tokio::spawn(async move {
        run_managed_relay_loop(
            "test",
            test_policy(),
            &stop_for_task,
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
