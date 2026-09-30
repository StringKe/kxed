use super::*;

async fn fired(handle: &FabricHandle, within: Duration) -> bool {
    tokio::time::timeout(within, handle.task_failure())
        .await
        .is_ok()
}

/// service 提前退出后 readiness 永久为 false，宿主必须能订阅到这个终局信号，而不是等到停机才读失败列表。
#[tokio::test]
async fn an_exited_service_task_fires_the_terminal_failure_signal() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    assert!(!fired(&handle, Duration::from_millis(50)).await);
    assert!(register_task(
        &handle.inner,
        TaskKind::Service,
        "test-service",
        async {},
    ));
    assert!(
        fired(&handle, Duration::from_secs(1)).await,
        "service exit did not fire the terminal failure signal"
    );
    assert!(!handle.is_ready());
    let failures = handle.task_failures();
    assert!(failures[0].contains("Fabric service test-service"));
    assert!(failures[0].contains("exited before shutdown"));
    handle.shutdown().await;
}

#[tokio::test]
async fn a_session_failure_fires_the_signal_for_every_subscriber() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    let early = handle.clone();
    let waiting = tokio::spawn(async move { early.task_failure().await });
    tokio::task::yield_now().await;
    let hook = session_failure_hook(&handle.inner);
    hook("Fabric session reader panicked".into());
    tokio::time::timeout(Duration::from_secs(1), waiting)
        .await
        .expect("subscriber waiting before the failure was not woken")
        .expect("subscriber task");
    assert!(
        fired(&handle, Duration::from_secs(1)).await,
        "a subscriber arriving after the failure must return at once"
    );
    assert_eq!(
        handle.task_failures(),
        vec!["Fabric session reader panicked"]
    );
    handle.shutdown().await;
}

/// 正常停机让 service 结束不是失败，信号不得触发。
#[tokio::test]
async fn orderly_shutdown_does_not_fire_the_terminal_failure_signal() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    handle.shutdown().await;
    assert!(!fired(&handle, Duration::from_millis(100)).await);
    assert!(handle.task_failures().is_empty());
}
