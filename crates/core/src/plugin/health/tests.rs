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

/// drain 中某个 hook 失败只记入 health，accepting 要保持到 manager 在 drain 全部结束后统一关闭。
#[test]
fn a_failure_while_draining_keeps_admission_open_until_the_manager_closes_it() {
    let readiness = PluginReadiness::default();
    let health = readiness.health("transport");
    readiness.install(vec![health.clone()]);
    health.ready();
    assert!(readiness.set_accepting(true));

    readiness.set_draining();
    health.not_ready_soft("plugin is draining");
    health.fail("drain: timed out");
    health.not_ready("dependency unavailable");
    assert!(readiness.is_ready());
    assert!(health.has_failed());

    assert!(readiness.set_accepting(false));
    assert!(!readiness.is_ready());
}

/// drain 开始前已被关闭的 accepting 不能在 drain 窗口里被 health 恢复重新打开。
#[test]
fn recovery_while_draining_never_reopens_admission() {
    let readiness = PluginReadiness::default();
    let health = readiness.health("database");
    readiness.install(vec![health.clone()]);
    health.ready();
    assert!(readiness.set_accepting(true));
    health.not_ready("probe unavailable");
    assert!(!readiness.is_ready());

    readiness.set_draining();
    health.ready();
    assert!(!readiness.is_ready());
}

/// 被拒的开启请求不能留下「已请求」：否则之后 health 恢复会替从未激活的进程打开 accepting。
#[test]
fn a_rejected_activation_never_opens_admission_on_recovery() {
    let readiness = PluginReadiness::default();
    let health = readiness.health("database");
    readiness.install(vec![health.clone()]);
    assert!(!readiness.set_accepting(true));

    health.ready();
    assert!(!readiness.is_ready());
    assert!(readiness.set_accepting(true));
    assert!(readiness.is_ready());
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

#[test]
fn health_gate_degrades_only_after_consecutive_failures_and_recovers_on_one_success() {
    let mut gate = HealthGate::new(3);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), Some(HealthVerdict::NotReady));
    assert!(gate.is_degraded());
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(true), Some(HealthVerdict::Ready));
    assert!(!gate.is_degraded());

    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(true), None);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), None);
    assert_eq!(gate.record(false), Some(HealthVerdict::NotReady));
}
