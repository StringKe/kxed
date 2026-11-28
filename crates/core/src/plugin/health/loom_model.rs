use super::*;
use loom::thread;

/// 终局失败与探针恢复并发：无论哪一方先，最终都不可 ready，admission 也不会被重开。
#[test]
fn a_terminal_failure_wins_over_a_concurrent_probe_recovery() {
    loom::model(|| {
        let readiness = PluginReadiness::default();
        let health = readiness.health("database");
        readiness.install(vec![health.clone()]);
        health.ready();
        assert!(readiness.set_accepting(true));
        health.not_ready("probe unavailable");
        assert!(!readiness.is_ready());

        let recovering = {
            let health = health.clone();
            thread::spawn(move || health.ready())
        };
        let failing = {
            let health = health.clone();
            thread::spawn(move || health.fail("worker task exited"))
        };
        recovering.join().unwrap();
        failing.join().unwrap();

        assert!(!health.is_ready());
        assert!(!readiness.is_ready());
        assert!(health.has_failed());
    });
}

/// drain 开始后 hook 的并发失败只记入 health，accepting 保持到 manager 统一关闭。
#[test]
fn a_failure_after_draining_starts_keeps_admission_open() {
    loom::model(|| {
        let readiness = PluginReadiness::default();
        let health = readiness.health("transport");
        readiness.install(vec![health.clone()]);
        health.ready();
        assert!(readiness.set_accepting(true));
        readiness.set_draining();

        let failing = {
            let health = health.clone();
            thread::spawn(move || health.fail("drain: timed out"))
        };
        let soft = {
            let health = health.clone();
            thread::spawn(move || health.not_ready_soft("plugin is draining"))
        };
        failing.join().unwrap();
        soft.join().unwrap();

        assert!(readiness.is_ready());
        assert!(readiness.is_draining());
        assert!(health.has_failed());
    });
}

/// 恢复与开启请求并发：accepting 打开当且仅当开启请求被接受，unready 归零不替未激活的进程开门。
#[test]
fn acceptance_follows_the_request_not_the_recovery() {
    loom::model(|| {
        let readiness = PluginReadiness::default();
        let health = readiness.health("database");
        readiness.install(vec![health.clone()]);

        let recovering = {
            let health = health.clone();
            thread::spawn(move || health.ready())
        };
        let requesting = {
            let readiness = readiness.clone();
            thread::spawn(move || readiness.set_accepting(true))
        };
        recovering.join().unwrap();
        let accepted = requesting.join().unwrap();

        assert_eq!(readiness.is_ready(), accepted);
        assert!(health.is_ready());
    });
}
