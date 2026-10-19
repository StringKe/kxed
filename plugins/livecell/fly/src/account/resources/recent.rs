//! 列表页一次 mount 或事件要按行、按动作判定几十次，调用者的角色与刚列出的行在 `REUSE` 内复用，不再逐次查库。
//! 复用只用于决定显示什么：写入前一律重读，按钮显隐最多滞后 `REUSE`。

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 一次 mount 连同它的行级判定在这个时长内完成；比它更久的读数重新查库。
pub(super) const REUSE: Duration = Duration::from_secs(1);

/// 进程里同时打开账户页与成员页的人与行数有限，超出时先清掉过期的条目，仍满就不再记，退回逐次查库。
const CAPACITY: usize = 4096;

pub(super) struct Recent<K, V>(Arc<Mutex<HashMap<K, (Instant, V)>>>);

impl<K, V> Clone for Recent<K, V> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K, V> Default for Recent<K, V> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(HashMap::new())))
    }
}

impl<K: Eq + Hash, V: Clone> Recent<K, V> {
    pub(super) fn get(&self, key: &K) -> Option<V> {
        let entries = self.0.lock().ok()?;
        let (at, value) = entries.get(key)?;
        (at.elapsed() < REUSE).then(|| value.clone())
    }

    pub(super) fn put(&self, key: K, value: V) {
        let Ok(mut entries) = self.0.lock() else {
            return;
        };
        if entries.len() >= CAPACITY {
            entries.retain(|_, (at, _)| at.elapsed() < REUSE);
        }
        if entries.len() < CAPACITY || entries.contains_key(&key) {
            entries.insert(key, (Instant::now(), value));
        }
    }

    pub(super) fn forget(&self, key: &K) {
        if let Ok(mut entries) = self.0.lock() {
            entries.remove(key);
        }
    }
}
