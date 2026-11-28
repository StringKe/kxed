//! 已启用的请求记录者与本进程是否在记录：两者在同一把写锁内更新，读者只做一次 Acquire 过滤。

use crate::inspect::sync::atomic::{AtomicBool, Ordering};
use crate::inspect::sync::{RwLock, RwLockReadGuard};
use std::sync::Arc;

pub(crate) struct ArmState<T> {
    active: RwLock<Vec<Arc<T>>>,
    armed: AtomicBool,
}

impl<T> ArmState<T> {
    #[cfg(not(all(kxed_loom, test)))]
    pub(crate) const fn new() -> Self {
        Self {
            active: RwLock::new(Vec::new()),
            armed: AtomicBool::new(false),
        }
    }

    #[cfg(all(kxed_loom, test))]
    pub(crate) fn new() -> Self {
        Self {
            active: RwLock::new(Vec::new()),
            armed: AtomicBool::new(false),
        }
    }

    pub(crate) fn is_armed(&self) -> bool {
        self.armed.load(Ordering::Acquire)
    }

    /// 同一记录者重复挂载只出现一次；标志在写锁内推进，与表内容保持一致。
    pub(crate) fn arm(&self, entry: Arc<T>) {
        let mut active = self.active.write();
        if !active.iter().any(|current| Arc::ptr_eq(current, &entry)) {
            active.push(entry);
        }
        self.armed.store(true, Ordering::Release);
    }

    pub(crate) fn disarm(&self, entry: &Arc<T>) {
        let mut active = self.active.write();
        active.retain(|current| !Arc::ptr_eq(current, entry));
        self.armed.store(!active.is_empty(), Ordering::Release);
    }

    pub(crate) fn active(&self) -> RwLockReadGuard<'_, Vec<Arc<T>>> {
        self.active.read()
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::ArmState;
    use loom::thread;
    use std::sync::Arc;

    /// 同一个记录者被并发挂载时只登记一次。
    #[test]
    fn a_concurrently_attached_entry_is_registered_once() {
        loom::model(|| {
            let state = Arc::new(ArmState::<()>::new());
            let entry = Arc::new(());
            let callers: Vec<_> = (0..2)
                .map(|_| {
                    let state = state.clone();
                    let entry = entry.clone();
                    thread::spawn(move || state.arm(entry))
                })
                .collect();
            for caller in callers {
                caller.join().unwrap();
            }
            assert_eq!(state.active().len(), 1);
            assert!(state.is_armed());
        });
    }

    /// 摘除与挂载交错时，标志与表内容同步：终态只能是「已武装且有一条」或「未武装且为空」。
    /// 把标志的写入挪出写锁，交错后就会停在「已武装但表为空」。
    #[test]
    fn concurrent_attach_and_detach_keep_the_flag_in_step_with_the_table() {
        loom::model(|| {
            let state = Arc::new(ArmState::<()>::new());
            let entry = Arc::new(());
            let attach = {
                let state = state.clone();
                let entry = entry.clone();
                thread::spawn(move || state.arm(entry))
            };
            let detach = {
                let state = state.clone();
                let entry = entry.clone();
                thread::spawn(move || state.disarm(&entry))
            };
            attach.join().unwrap();
            detach.join().unwrap();
            let armed = state.is_armed();
            let len = state.active().len();
            assert!(
                (armed && len == 1) || (!armed && len == 0),
                "armed={armed} len={len}"
            );
        });
    }
}
