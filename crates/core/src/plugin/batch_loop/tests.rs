use super::{BatchLoop, BatchLoopControl, BatchLoopOptions};
use crate::plugin::{BackgroundDrain, PluginReadiness, PluginStopSignal};
use crate::testing::EVENT_LIMIT;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Notify};

#[tokio::test]
async fn idle_waiting_and_unactivated_phases_keep_in_flight_zero() {
    let readiness = PluginReadiness::default();
    let activation = readiness.activation();
    let (stop_signal, stop) = PluginStopSignal::new();
    let drain = BackgroundDrain::new();
    let wake = Arc::new(Notify::new());
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let release = Arc::new(Notify::new());

    let task = tokio::spawn({
        let drain = drain.clone();
        let wake = Arc::clone(&wake);
        let release = Arc::clone(&release);
        async move {
            BatchLoop::new(
                BatchLoopOptions::fixed_delay(Duration::from_secs(60))
                    .with_initial_delay(Duration::from_secs(60))
                    .with_wake(wake),
            )
            .run(activation, stop, drain.clone(), move |batch| {
                let started_tx = started_tx.clone();
                let release = Arc::clone(&release);
                let drain = drain.clone();
                async move {
                    let _ = started_tx.send(drain.in_flight());
                    assert!(!batch.should_yield());
                    release.notified().await;
                }
            })
            .await;
        }
    });

    // 未激活期间不会进入首轮且 in_flight 为 0。
    tokio::task::yield_now().await;
    assert_eq!(drain.in_flight(), 0);
    assert!(started_rx.try_recv().is_err());

    // 激活后处于 initial_delay 等待期，in_flight 仍为 0。
    assert!(readiness.set_accepting(true));
    tokio::task::yield_now().await;
    assert_eq!(drain.in_flight(), 0);
    assert!(started_rx.try_recv().is_err());

    // 唤醒进入第 1 轮，运行期间 in_flight 为 1。
    wake.notify_one();
    let in_flight_during_batch = tokio::time::timeout(EVENT_LIMIT, started_rx.recv())
        .await
        .expect("batch should start after wake");
    assert_eq!(in_flight_during_batch, Some(1));
    assert_eq!(drain.in_flight(), 1);

    // 放行第 1 轮，进入轮间等待期后 in_flight 立即归零。
    release.notify_one();
    tokio::time::timeout(EVENT_LIMIT, async {
        while drain.in_flight() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("in_flight returns to zero while waiting between batches");
    assert!(started_rx.try_recv().is_err());

    stop_signal.cancel();
    tokio::time::timeout(EVENT_LIMIT, task)
        .await
        .expect("worker exits cleanly on stop")
        .unwrap();
    assert_eq!(drain.in_flight(), 0);
}

#[tokio::test]
async fn stop_finishes_current_batch_without_starting_another() {
    let readiness = PluginReadiness::default();
    assert!(readiness.set_accepting(true));
    let (stop_signal, stop) = PluginStopSignal::new();
    let drain = BackgroundDrain::new();
    let rounds = Arc::new(AtomicUsize::new(0));
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
    let finish_gate = Arc::new(Notify::new());

    let task = tokio::spawn({
        let activation = readiness.activation();
        let drain = drain.clone();
        let rounds = Arc::clone(&rounds);
        let finish_gate = Arc::clone(&finish_gate);
        async move {
            BatchLoop::fixed_delay(Duration::from_millis(1))
                .run(activation, stop, drain, move |batch| {
                    let rounds = Arc::clone(&rounds);
                    let entered_tx = entered_tx.clone();
                    let finish_gate = Arc::clone(&finish_gate);
                    async move {
                        let round = rounds.fetch_add(1, Ordering::SeqCst) + 1;
                        let _ = entered_tx.send(round);
                        finish_gate.notified().await;
                        assert!(batch.is_stopping());
                    }
                })
                .await;
        }
    });

    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, entered_rx.recv())
            .await
            .expect("first batch starts"),
        Some(1)
    );
    assert_eq!(drain.in_flight(), 1);

    // 批次进行中发出停机信号：当前批次尚未放行时不会强行取消。
    stop_signal.cancel();
    tokio::task::yield_now().await;
    assert!(!task.is_finished());
    assert_eq!(drain.in_flight(), 1);

    // 放行当前批次后立即退出，绝不再进入第 2 轮。
    finish_gate.notify_one();
    tokio::time::timeout(EVENT_LIMIT, task)
        .await
        .expect("worker exits after finishing active batch")
        .unwrap();
    assert_eq!(rounds.load(Ordering::SeqCst), 1);
    assert_eq!(drain.in_flight(), 0);
}

#[tokio::test]
async fn drain_pauses_new_batches_and_shutdown_drain_exits_after_active_batch() {
    let readiness = PluginReadiness::default();
    assert!(readiness.set_accepting(true));
    let (_stop_signal, stop) = PluginStopSignal::new();
    let drain = BackgroundDrain::new();
    let wake = Arc::new(Notify::new());
    let rounds = Arc::new(AtomicUsize::new(0));
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
    let finish_gate = Arc::new(Notify::new());

    let task = tokio::spawn({
        let activation = readiness.activation();
        let drain = drain.clone();
        let wake = Arc::clone(&wake);
        let rounds = Arc::clone(&rounds);
        let finish_gate = Arc::clone(&finish_gate);
        async move {
            BatchLoop::new(BatchLoopOptions::fixed_delay(Duration::from_millis(1)).with_wake(wake))
                .run(activation, stop, drain, move |batch| {
                    let rounds = Arc::clone(&rounds);
                    let entered_tx = entered_tx.clone();
                    let finish_gate = Arc::clone(&finish_gate);
                    async move {
                        let round = rounds.fetch_add(1, Ordering::SeqCst) + 1;
                        let _ = entered_tx.send(round);
                        finish_gate.notified().await;
                        assert!(batch.should_yield());
                        assert!(!batch.wait_for(Duration::from_secs(10)).await);
                    }
                })
                .await;
        }
    });

    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, entered_rx.recv())
            .await
            .expect("round 1 enters"),
        Some(1)
    );
    assert_eq!(drain.in_flight(), 1);

    // 预排空暂停：放行第 1 轮后 in_flight 归 0，且不会进入第 2 轮。
    drain.begin_drain();
    finish_gate.notify_one();
    tokio::time::timeout(EVENT_LIMIT, async {
        while drain.in_flight() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("in_flight drains to zero");
    wake.notify_one();
    tokio::task::yield_now().await;
    assert_eq!(rounds.load(Ordering::SeqCst), 1);
    assert!(!task.is_finished());

    // 解除预排空后继续进入第 2 轮。
    assert!(drain.cancel_drain());
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, entered_rx.recv())
            .await
            .expect("round 2 enters after resume"),
        Some(2)
    );
    assert_eq!(drain.in_flight(), 1);

    // 停机排空期间完成第 2 轮后无需显式 cancel stop 即可自动退出。
    drain.enter_shutdown();
    finish_gate.notify_one();
    tokio::time::timeout(EVENT_LIMIT, task)
        .await
        .expect("worker exits once shutdown drain finishes active batch")
        .unwrap();
    assert_eq!(rounds.load(Ordering::SeqCst), 2);
    assert_eq!(drain.in_flight(), 0);
}

#[tokio::test]
async fn fixed_rate_skip_supports_immediate_and_self_stop_controls() {
    let readiness = PluginReadiness::default();
    assert!(readiness.set_accepting(true));
    let (_stop_signal, stop) = PluginStopSignal::new();
    let drain = BackgroundDrain::new();
    let rounds = Arc::new(AtomicUsize::new(0));

    let task = tokio::spawn({
        let activation = readiness.activation();
        let drain = drain.clone();
        let rounds = Arc::clone(&rounds);
        async move {
            BatchLoop::fixed_rate_skip(Duration::from_millis(5))
                .run(activation, stop, drain, move |_| {
                    let rounds = Arc::clone(&rounds);
                    async move {
                        match rounds.fetch_add(1, Ordering::SeqCst) + 1 {
                            1 => BatchLoopControl::Immediate,
                            2 => BatchLoopControl::Continue,
                            _ => BatchLoopControl::Stop,
                        }
                    }
                })
                .await;
        }
    });

    tokio::time::timeout(EVENT_LIMIT, task)
        .await
        .expect("fixed rate loop stops on BatchLoopControl::Stop")
        .unwrap();
    assert_eq!(rounds.load(Ordering::SeqCst), 3);
    assert_eq!(drain.in_flight(), 0);
}
