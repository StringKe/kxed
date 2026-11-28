use crate::presence::sync::atomic::{AtomicBool, Ordering};
use crate::presence::sync::{Mutex, MutexGuard};

/// 关闭协议与写入串行化合在一处：`close` 在 mutation 锁内翻标志，持锁的 bind/unbind 在锁内复查，所以 `close` 返回之后不会再有新的本机 route 写进来。
pub(crate) struct ShutdownGate {
    closed: AtomicBool,
    mutation: Mutex<()>,
}

impl ShutdownGate {
    pub(crate) fn new() -> Self {
        Self {
            closed: AtomicBool::new(false),
            mutation: Mutex::new(()),
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(crate) fn close(&self) {
        let _mutation = self.mutation.lock();
        self.closed.store(true, Ordering::Release);
    }

    /// `Drop` 时 runtime 已没有其他引用，不可能有并发写入，不必取锁。
    pub(crate) fn close_unlocked(&self) {
        self.closed.store(true, Ordering::Release);
    }

    /// 取得 mutation 锁；调用方在锁内用 [`Self::is_closed`] 复查。
    pub(crate) fn enter(&self) -> MutexGuard<'_, ()> {
        self.mutation.lock()
    }

    /// 锁内复查已关闭时返回 `None`，调用方不得写入。
    pub(crate) fn enter_open(&self) -> Option<MutexGuard<'_, ()>> {
        let guard = self.mutation.lock();
        (!self.is_closed()).then_some(guard)
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::ShutdownGate;
    use crate::presence::sync::atomic::{AtomicU64, Ordering};
    use loom::sync::Arc;
    use loom::thread;

    /// 关闭返回那一刻已提交的写入数是最终值：锁外快路漏看标志的 bind 必须被锁内复查拒掉。
    #[test]
    fn no_route_is_written_after_close_returns() {
        loom::model(|| {
            let gate = Arc::new(ShutdownGate::new());
            let writes = Arc::new(AtomicU64::new(0));
            let binder = {
                let gate = gate.clone();
                let writes = writes.clone();
                thread::spawn(move || {
                    if gate.is_closed() {
                        return;
                    }
                    let Some(_mutation) = gate.enter_open() else {
                        return;
                    };
                    writes.fetch_add(1, Ordering::AcqRel);
                })
            };
            let closer = {
                let gate = gate.clone();
                let writes = writes.clone();
                thread::spawn(move || {
                    gate.close();
                    writes.load(Ordering::Acquire)
                })
            };
            binder.join().unwrap();
            let at_close = closer.join().unwrap();
            assert_eq!(writes.load(Ordering::Acquire), at_close);
        });
    }
}
