#![cfg_attr(not(feature = "templates-autoreload"), allow(dead_code))]

//! 模板目录复查线程的停止信号：句柄停止时置位并唤醒，后台线程据此结束；指纹只由复查线程发布，读者取最近一次完整扫描的值。

use crate::templates::sync::atomic::{AtomicU64, Ordering};
use crate::templates::sync::{Condvar, Mutex};
use std::time::Duration;

pub(crate) struct StopSignal {
    latest: AtomicU64,
    stopped: Mutex<bool>,
    wake: Condvar,
}

impl StopSignal {
    pub(crate) fn new(initial: u64) -> Self {
        Self {
            latest: AtomicU64::new(initial),
            stopped: Mutex::new(false),
            wake: Condvar::new(),
        }
    }

    pub(crate) fn current(&self) -> u64 {
        self.latest.load(Ordering::Acquire)
    }

    pub(crate) fn publish(&self, value: u64) {
        self.latest.store(value, Ordering::Release);
    }

    pub(crate) fn stop(&self) {
        *self.stopped.lock() = true;
        self.wake.notify_all();
    }

    /// 等到停止或一个复查间隔到期；返回 `true` 表示已停止。
    pub(crate) fn wait_for_stop(&self, timeout: Duration) -> bool {
        let stopped = self.stopped.lock();
        let (stopped, _) = self
            .wake
            .wait_timeout_while(stopped, timeout, |stopped| !*stopped);
        *stopped
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::StopSignal;
    use loom::sync::Arc;
    use loom::thread;
    use std::time::Duration;

    /// stop 之后等待方一定看到标志；扫描线程见到停止立即退出，读者的最终值保持为最后一次扫描值。
    #[test]
    fn a_stopped_scanner_exits_and_its_last_publish_is_visible() {
        loom::model(|| {
            let signal = Arc::new(StopSignal::new(0));
            let scanner = {
                let signal = signal.clone();
                thread::spawn(move || {
                    let mut seen = 0;
                    loop {
                        if signal.wait_for_stop(Duration::from_millis(1)) {
                            return seen;
                        }
                        seen += 1;
                        signal.publish(seen);
                    }
                })
            };
            let stopper = {
                let signal = signal.clone();
                thread::spawn(move || signal.stop())
            };
            let seen = scanner.join().unwrap();
            stopper.join().unwrap();
            assert_eq!(signal.current(), seen);
        });
    }

    /// 先停止再等待也必须立即返回，不能错过已经置位的标志。
    #[test]
    fn a_stop_before_the_wait_is_not_lost() {
        loom::model(|| {
            let signal = Arc::new(StopSignal::new(3));
            let stopper = {
                let signal = signal.clone();
                thread::spawn(move || signal.stop())
            };
            let waiter = {
                let signal = signal.clone();
                thread::spawn(move || signal.wait_for_stop(Duration::from_millis(1)))
            };
            assert!(waiter.join().unwrap());
            stopper.join().unwrap();
            assert_eq!(signal.current(), 3);
        });
    }
}
