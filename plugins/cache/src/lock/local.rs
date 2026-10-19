//! 进程内后端的锁表：与有界的缓存值分开存放，容量淘汰、`time_to_idle`、`invalidate` 与 `invalidate_all` 都碰不到锁，
//! 锁只按自己的 `ttl` 到期。

use crate::CacheKey;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct LocalLocks {
    held: Mutex<HashMap<CacheKey, Held>>,
    unshared_warning: AtomicBool,
}

struct Held {
    owner: String,
    /// `None` 是超出 `Instant` 可表示范围的期限，按不过期处理，与缓存值的期限同一规则。
    deadline: Option<Instant>,
}

impl Held {
    fn is_live(&self, now: Instant) -> bool {
        self.deadline.is_none_or(|deadline| deadline > now)
    }
}

impl LocalLocks {
    /// 启动档命令进程调用：每个命令进程各有一份锁表，命令之间不互斥，第一次取锁时写一条 warn。
    pub(crate) fn warn_on_first_lock(&self) {
        self.unshared_warning.store(true, Ordering::Relaxed);
    }

    pub(crate) fn lock(&self, key: CacheKey, owner: &str, ttl: Duration) -> bool {
        if self.unshared_warning.swap(false, Ordering::Relaxed) {
            tracing::warn!(
                "cache: try_lock on the memory backend only excludes callers in this command process; \
                 set cache.backend = \"redis\" so that two runs of a command exclude each other"
            );
        }
        let now = Instant::now();
        let mut held = locked(&self.held);
        held.retain(|_, entry| entry.is_live(now));
        if held.contains_key(&key) {
            return false;
        }
        let deadline = now.checked_add(ttl);
        held.insert(
            key,
            Held {
                owner: owner.to_owned(),
                deadline,
            },
        );
        true
    }

    /// 只删仍是 `owner` 且未到期的锁；已到期的自己的锁一并清掉，但返回 `false`。
    pub(crate) fn unlock(&self, key: &str, owner: &str) -> bool {
        let mut held = locked(&self.held);
        let Some(entry) = held.get(key) else {
            return false;
        };
        if entry.owner != owner {
            return false;
        }
        let live = entry.is_live(Instant::now());
        held.remove(key);
        live
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
