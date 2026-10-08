use crate::{TaskService, TaskSettings};
use kxed_core::plugin::PluginStopSignal;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const SCHEDULER_EXIT_LIMIT: Duration = Duration::from_secs(30);

/// 持 scheduler 锁把 supervisor 卡在授权检查与退出检查之间，begin_drain 与 barrier 停止 Task 都落进这段窗口。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_drain_authorized_while_the_supervisor_is_mid_check_waits_for_plugin_stop() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    let (signal, stop) = PluginStopSignal::new();
    let draining = CancellationToken::new();
    let mut supervisor = {
        let _scheduler = service
            .inner
            .scheduler
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let supervisor = tokio::spawn(service.clone().supervise(stop, draining.clone()));
        std::thread::sleep(Duration::from_millis(200));
        draining.cancel();
        let runtime = &service.inner.runtime;
        runtime.shutdown_requested.store(true, Ordering::Release);
        runtime.stopping.store(true, Ordering::Release);
        runtime.notify.notify_one();
        let started = Instant::now();
        while !runtime.done.load(Ordering::Acquire) {
            assert!(
                started.elapsed() < SCHEDULER_EXIT_LIMIT,
                "scheduler did not stop"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        supervisor
    };

    let early = tokio::time::timeout(Duration::from_millis(200), &mut supervisor).await;
    assert!(
        early.is_err(),
        "supervisor returned before plugin stop: {early:?}"
    );
    signal.cancel();
    let result = tokio::time::timeout(SCHEDULER_EXIT_LIMIT, supervisor)
        .await
        .expect("supervisor returns")
        .expect("supervisor joins");
    assert!(result.is_ok(), "{result:?}");
    service.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scheduler_stopped_outside_plugin_drain_is_still_reported() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    let (_signal, stop) = PluginStopSignal::new();
    let supervisor = tokio::spawn(service.clone().supervise(stop, CancellationToken::new()));
    service.shutdown().await.unwrap();

    let error = tokio::time::timeout(SCHEDULER_EXIT_LIMIT, supervisor)
        .await
        .expect("supervisor returns")
        .expect("supervisor joins")
        .expect_err("an unauthorized stop is a lifecycle failure");
    assert_eq!(
        error.to_string(),
        "Task scheduler stopped before plugin drain"
    );
}
