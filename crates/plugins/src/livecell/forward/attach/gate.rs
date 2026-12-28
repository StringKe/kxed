//! attachment 登记表的入口关闭协议：关闭与清表在同一把锁里完成，插入在锁内复查关闭标志。

use crate::livecell::mesh::OwnerId;
use crate::livecell::sync::atomic::{AtomicBool, Ordering};
use crate::livecell::sync::{Mutex, MutexGuard};
use std::collections::HashMap;
use std::hash::Hash;
use std::time::Instant;

pub(crate) struct Gate<K, V> {
    closed: AtomicBool,
    inner: Mutex<Table<K, V>>,
}

/// 登记表与 `detached`、`absent` 两份记录放在同一把锁里：Detach 的墓碑检查与 attach 插入必须原子。
pub(crate) struct Table<K, V> {
    pub(crate) attached: HashMap<K, V>,
    pub(crate) detached: HashMap<K, Instant>,
    pub(crate) absent: HashMap<OwnerId, Instant>,
}

impl<K, V> Default for Table<K, V> {
    fn default() -> Self {
        Self {
            attached: HashMap::new(),
            detached: HashMap::new(),
            absent: HashMap::new(),
        }
    }
}

impl<K, V> Default for Gate<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> Gate<K, V> {
    pub(crate) fn new() -> Self {
        Self {
            closed: AtomicBool::new(false),
            inner: Mutex::new(Table::default()),
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Table<K, V>> {
        self.inner.lock()
    }
}

impl<K: Eq + Hash, V> Gate<K, V> {
    /// 锁内复查关闭标志与 `admit` 的判定；不接纳时把值原样退回。
    pub(crate) fn insert_if_open(
        &self,
        key: K,
        value: V,
        admit: impl FnOnce(&mut Table<K, V>, &K) -> bool,
    ) -> Result<(), V> {
        let mut table = self.inner.lock();
        if self.closed.load(Ordering::Acquire) || !admit(&mut table, &key) {
            return Err(value);
        }
        table.attached.insert(key, value);
        Ok(())
    }

    /// 先关入口再清表：返回之后不会再有新条目插入。
    pub(crate) fn close_and_drain(&self) -> Vec<(K, V)> {
        self.close();
        self.inner.lock().attached.drain().collect()
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::Gate;
    use loom::thread;
    use std::sync::Arc;

    /// drain 之后表一定为空，也不会再接纳新的 attachment；成功挂上的连接都被 drain 带走。
    #[test]
    fn a_drained_gate_stays_empty_and_refuses_later_entries() {
        loom::model(|| {
            let gate = Arc::new(Gate::<u64, u64>::new());
            let attacher = {
                let gate = gate.clone();
                thread::spawn(move || gate.insert_if_open(1, 1, |_, _| true).is_ok())
            };
            let reaper = {
                let gate = gate.clone();
                thread::spawn(move || gate.close_and_drain())
            };
            let attached = attacher.join().unwrap();
            let drained = reaper.join().unwrap();
            assert!(gate.lock().attached.is_empty());
            if attached {
                assert_eq!(drained.len(), 1);
            }
            assert!(gate.insert_if_open(2, 2, |_, _| true).is_err());
        });
    }
}
