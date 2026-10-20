//! 进程内后端的锁表：与有界的缓存值分开存放，容量淘汰、`time_to_idle`、`invalidate` 与 `invalidate_all` 都碰不到锁，
//! 锁只按自己的 `ttl` 到期。表按到期时刻另建有序索引，取锁时只弹出已到期的条目，不扫描全表。

use crate::{CacheError, CacheKey};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 与进程内限流每个 quota 的 key 上限同值；满表时新 key 的取锁返回 `Unavailable`，不越过上限放行。
pub(crate) const MAX_LOCAL_LOCKS: usize = 65_536;

#[derive(Default)]
pub(crate) struct LocalLocks {
    table: Mutex<Table>,
    unshared_warning: AtomicBool,
}

#[derive(Default)]
struct Table {
    held: HashMap<CacheKey, Held>,
    deadlines: BTreeSet<(Instant, CacheKey)>,
    full_warned: bool,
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

impl Table {
    fn purge(&mut self, now: Instant) {
        while let Some((deadline, _)) = self.deadlines.first() {
            if *deadline > now {
                break;
            }
            if let Some((_, key)) = self.deadlines.pop_first() {
                self.held.remove(&key);
            }
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some((
            key,
            Held {
                deadline: Some(deadline),
                ..
            },
        )) = self.held.remove_entry(key)
        {
            self.deadlines.remove(&(deadline, key));
        }
    }
}

impl LocalLocks {
    /// 启动档命令进程调用：每个命令进程各有一份锁表，命令之间不互斥，第一次取锁时写一条 warn。
    pub(crate) fn warn_on_first_lock(&self) {
        self.unshared_warning.store(true, Ordering::Relaxed);
    }

    pub(crate) fn lock(
        &self,
        key: CacheKey,
        owner: &str,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        if self.unshared_warning.swap(false, Ordering::Relaxed) {
            tracing::warn!(
                "cache: try_lock on the memory backend only excludes callers in this command process; \
                 set cache.backend = \"redis\" so that two runs of a command exclude each other"
            );
        }
        self.lock_at(key, owner, ttl, Instant::now())
    }

    pub(crate) fn lock_at(
        &self,
        key: CacheKey,
        owner: &str,
        ttl: Duration,
        now: Instant,
    ) -> Result<bool, CacheError> {
        let mut table = lock_ignoring_poison(&self.table);
        table.purge(now);
        if table.held.contains_key(&key) {
            return Ok(false);
        }
        if table.held.len() >= MAX_LOCAL_LOCKS {
            if !std::mem::replace(&mut table.full_warned, true) {
                tracing::warn!(limit = MAX_LOCAL_LOCKS, "cache: the memory backend lock table is full; try_lock on a new key returns Unavailable until locks are released or expire");
            }
            return Err(CacheError::Unavailable);
        }
        table.full_warned = false;
        let deadline = now.checked_add(ttl);
        if let Some(deadline) = deadline {
            table.deadlines.insert((deadline, key.clone()));
        }
        table.held.insert(
            key,
            Held {
                owner: owner.to_owned(),
                deadline,
            },
        );
        Ok(true)
    }

    /// 只删仍是 `owner` 且未到期的锁；已到期的自己的锁一并清掉，但返回 `false`。
    pub(crate) fn unlock(&self, key: &str, owner: &str) -> bool {
        self.unlock_at(key, owner, Instant::now())
    }

    pub(crate) fn unlock_at(&self, key: &str, owner: &str, now: Instant) -> bool {
        let mut table = lock_ignoring_poison(&self.table);
        let Some(entry) = table.held.get(key) else {
            return false;
        };
        if entry.owner != owner {
            return false;
        }
        let live = entry.is_live(now);
        table.remove(key);
        live
    }

    /// 锁表条目数与到期索引条目数；后者不含不过期的锁。
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize) {
        let table = lock_ignoring_poison(&self.table);
        (table.held.len(), table.deadlines.len())
    }
}

fn lock_ignoring_poison<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
