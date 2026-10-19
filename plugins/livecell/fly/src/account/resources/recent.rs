//! 列表页一次 mount 或事件要按行、按动作判定几十次，调用者的角色与刚列出的行在 `REUSE` 内复用，不再逐次查库。
//! 复用只用于决定显示什么：写入前一律重读，按钮显隐最多滞后 `REUSE`。

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 一次 mount 连同它的行级判定在这个时长内完成；比它更久的读数重新查库。
pub(super) const REUSE: Duration = Duration::from_secs(1);

/// 进程里同时打开用户管理页与成员页的人与行数有限，超出时淘汰最早写入的条目，表的大小不随访问量增长。
const CAPACITY: usize = 4096;

/// `order` 按写入时间排列，同一个键重写时旧位置留在队列里，弹出时与表里的时间对不上就跳过。
/// 淘汰只从队头弹出，每次写入的摊还成本是常数，不在锁内扫整张表。
struct Entries<K, V> {
    values: HashMap<K, (Instant, V)>,
    order: VecDeque<(Instant, K)>,
}

pub(super) struct Recent<K, V>(Arc<Mutex<Entries<K, V>>>);

impl<K, V> Clone for Recent<K, V> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K, V> Default for Recent<K, V> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Entries {
            values: HashMap::new(),
            order: VecDeque::new(),
        })))
    }
}

impl<K: Eq + Hash + Clone, V: Clone> Recent<K, V> {
    pub(super) fn get(&self, key: &K) -> Option<V> {
        let entries = self.0.lock().ok()?;
        let (at, value) = entries.values.get(key)?;
        (at.elapsed() < REUSE).then(|| value.clone())
    }

    pub(super) fn put(&self, key: K, value: V) {
        let Ok(mut entries) = self.0.lock() else {
            return;
        };
        let now = Instant::now();
        entries.order.push_back((now, key.clone()));
        entries.values.insert(key, (now, value));
        while entries.values.len() > CAPACITY || entries.order.len() > 2 * CAPACITY {
            let Some((at, oldest)) = entries.order.pop_front() else {
                break;
            };
            if entries
                .values
                .get(&oldest)
                .is_some_and(|(written, _)| *written == at)
            {
                entries.values.remove(&oldest);
            }
        }
    }

    pub(super) fn forget(&self, key: &K) {
        if let Ok(mut entries) = self.0.lock() {
            entries.values.remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Recent, CAPACITY};

    /// 表满时淘汰最早写入的条目，最新写入的总能读回；同一个键反复重写不会把队列撑大。
    #[test]
    fn a_full_table_evicts_the_oldest_entries() {
        let recent = Recent::default();
        for key in 0..CAPACITY + 10 {
            recent.put(key, key);
        }
        assert_eq!(recent.get(&0), None);
        assert_eq!(recent.get(&(CAPACITY + 9)), Some(CAPACITY + 9));
        for _ in 0..3 * CAPACITY {
            recent.put(1, 1);
        }
        let entries = recent.0.lock().unwrap();
        assert!(
            entries.order.len() <= 2 * CAPACITY,
            "{}",
            entries.order.len()
        );
        assert!(entries.values.len() <= CAPACITY);
    }
}
