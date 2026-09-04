use super::*;
#[test]
fn transient_health_recovers_admission_but_terminal_failure_does_not() {
    let readiness = PluginReadiness::default();
    let health = readiness.health("database");
    readiness.install(vec![health.clone()]);

    health.ready();
    assert!(readiness.set_accepting(true));
    assert!(readiness.is_ready());

    health.not_ready("database unavailable");
    assert!(!readiness.is_ready());
    assert_eq!(
        health.transient_reason().as_deref(),
        Some("database unavailable")
    );

    health.ready();
    assert!(readiness.is_ready());
    assert_eq!(health.transient_reason(), None);

    health.fail("probe task exited");
    health.ready();
    assert!(!readiness.is_ready());
    assert_eq!(health.failures(), vec!["probe task exited"]);
}

#[test]
fn concurrent_probe_recovery_never_reopens_admission_after_a_terminal_failure() {
    for _ in 0..512 {
        let readiness = PluginReadiness::default();
        let health = readiness.health("database");
        readiness.install(vec![health.clone()]);
        health.ready();
        assert!(readiness.set_accepting(true));
        health.not_ready("probe unavailable");

        let barrier = Arc::new(std::sync::Barrier::new(2));
        std::thread::scope(|scope| {
            let start = barrier.clone();
            let recovering = health.clone();
            scope.spawn(move || {
                start.wait();
                recovering.ready();
            });
            let start = barrier.clone();
            let failing = health.clone();
            scope.spawn(move || {
                start.wait();
                failing.fail("worker task exited");
            });
        });

        assert!(!health.is_ready());
        assert!(!readiness.is_ready());
    }
}


/// 依赖探测的软失败只应摘掉本 plugin 的 readiness，全局 admission 继续开着，
/// 本机才不会因为一次 DB 抖动退出放置候选集。
#[test]
fn a_soft_not_ready_keeps_global_admission_open() {
    let readiness = PluginReadiness::default();
    let health = readiness.health("database");
    readiness.install(vec![health.clone()]);

    health.ready();
    assert!(readiness.set_accepting(true));

    health.not_ready_soft("probe timed out");
    assert!(readiness.is_ready());
    let status = readiness.statuses().remove(0);
    assert!(!status.ready);
    assert_eq!(status.transient_reason.as_deref(), Some("probe timed out"));

    health.ready();
    assert!(readiness.is_ready());

    health.not_ready("probe timed out");
    assert!(!readiness.is_ready());
}

/// drain 窗口会给每个 plugin 打上 not_ready_soft，能力准入若跟着关闭，
/// 收尾中的实体调用会在 deactivate 之前就被判失效。
#[test]
fn has_failed_only_tracks_terminal_failures() {
    let readiness = PluginReadiness::default();
    let health = readiness.health("resident");
    readiness.install(vec![health.clone()]);

    health.ready();
    assert!(!health.has_failed());

    health.not_ready_soft("plugin is draining");
    assert!(!health.has_failed());

    health.not_ready("dependency unavailable");
    assert!(!health.has_failed());

    health.fail("worker task exited");
    assert!(health.has_failed());
    assert_eq!(readiness.statuses().remove(0).failure_count, 1);

    health.fail("second worker exited");
    assert!(health.has_failed());
    assert_eq!(readiness.statuses().remove(0).failure_count, 2);
}
