use super::*;
use std::io::ErrorKind;

#[test]
fn log_window_admits_once_per_interval_and_reports_suppressed() {
    let window = LogWindow::new(Duration::from_secs(10));
    let start = Instant::now();
    assert_eq!(window.admit(start), Some(0));
    for _ in 0..4 {
        assert_eq!(window.admit(start + Duration::from_secs(1)), None);
    }
    assert_eq!(window.admit(start + Duration::from_secs(10)), Some(4));
    assert_eq!(window.admit(start + Duration::from_secs(11)), None);
    assert_eq!(
        window.admit_forced(start + Duration::from_secs(12), true),
        Some(1)
    );
}

#[test]
fn keyed_log_window_isolates_keys() {
    let gate = KeyedLogWindow::default_window();
    let start = Instant::now();
    assert_eq!(gate.admit(ErrorKind::StorageFull, start), Some(0));
    assert_eq!(gate.admit(ErrorKind::StorageFull, start), None);
    assert_eq!(
        gate.admit(ErrorKind::StorageFull, start + DEFAULT_LOG_WINDOW / 2),
        None
    );
    assert_eq!(gate.admit(ErrorKind::ReadOnlyFilesystem, start), Some(0));
    assert_eq!(
        gate.admit(ErrorKind::StorageFull, start + DEFAULT_LOG_WINDOW),
        Some(2)
    );
    assert_eq!(
        gate.admit(ErrorKind::StorageFull, start + DEFAULT_LOG_WINDOW),
        None
    );
}

#[test]
fn keyed_str_window_reuses_keys() {
    let windows = KeyedLogWindow::<Box<str>>::new(Duration::from_secs(10));
    let start = Instant::now();
    assert_eq!(windows.admit_str("/a", start), Some(0));
    assert_eq!(windows.admit_str("/a", start), None);
    assert_eq!(windows.admit_str("/b", start), Some(0));
    assert_eq!(
        windows.admit_str("/a", start + Duration::from_secs(10)),
        Some(1)
    );
}

#[test]
fn warn_window_merges_within_window() {
    let window = WarnWindow::default();
    assert_eq!(window.admit_at_ms(0), Some(0));
    for now in [1, 30_000, 59_999] {
        assert_eq!(window.admit_at_ms(now), None);
    }
    assert_eq!(window.admit_at_ms(60_000), Some(3));
    assert_eq!(window.admit_at_ms(60_001), None);
    assert_eq!(window.admit_at_ms(500_000), Some(1));
}

#[test]
fn sec_throttle_admits_once_per_window() {
    let throttle = SecThrottle::new(10);
    assert!(throttle.is_due(10));
    assert!(!throttle.is_due(10));
    assert!(!throttle.is_due(19));
    assert!(throttle.is_due(20));
}

#[cfg(kxed_loom)]
mod loom_model {
    use super::{SecThrottle, WarnWindow};
    use loom::sync::atomic::Ordering;
    use loom::sync::Arc;
    use loom::thread;

    /// 同一秒里的并发调用只放行一条：拿到同一先前读数的线程不能都认为窗口已过。
    #[test]
    fn sec_throttle_only_one_caller_in_the_same_window_is_admitted() {
        loom::model(|| {
            let throttle = Arc::new(SecThrottle::new(10));
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let throttle = throttle.clone();
                    thread::spawn(move || throttle.is_due(10))
                })
                .collect();
            let admitted = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .filter(|admitted| *admitted)
                .count();
            assert_eq!(admitted, 1);
        });
    }

    /// 同一窗口的并发失败至多一条 warn，其余进入下一次的 suppressed，失败总数不丢。
    #[test]
    fn warn_window_one_warning_per_window_and_every_failure_is_counted() {
        loom::model(|| {
            let window = Arc::new(WarnWindow::default());
            let fail = || {
                let window = window.clone();
                thread::spawn(move || window.record(1_000, 30_000))
            };
            let first = fail();
            let second = fail();
            let first = first.join().unwrap();
            let second = second.join().unwrap();
            let mut warned = 0;
            let mut suppressed = 0;
            for outcome in [first, second] {
                if let Some(count) = outcome {
                    warned += 1;
                    suppressed += count;
                }
            }
            assert!(warned <= 1, "one window wrote {warned} warnings");
            let closing = window
                .record(1_000_000, 30_000)
                .expect("closing window warns");
            assert_eq!(warned + 1 + suppressed + closing, 3);
        });
    }

    /// 同一窗口内的并发拒绝只放行一条日志，放行的那条报出的合并数加上窗口残留计数等于拒绝总数。
    #[test]
    fn warn_window_concurrent_rejections_admit_one_warning_and_account_for_the_rest() {
        loom::model(|| {
            let window = Arc::new(WarnWindow::default());
            let workers: Vec<_> = (0..3)
                .map(|_| {
                    let window = Arc::clone(&window);
                    thread::spawn(move || window.admit_at_ms(5))
                })
                .collect();
            let admitted: Vec<Option<u64>> = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect();
            let merged: u64 = admitted.iter().flatten().sum();
            assert_eq!(admitted.iter().filter(|result| result.is_some()).count(), 1);
            assert_eq!(merged + window.suppressed.load(Ordering::Acquire), 2);
        });
    }
}
