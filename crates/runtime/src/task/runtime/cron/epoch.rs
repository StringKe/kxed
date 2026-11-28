use crate::task::sync::atomic::{AtomicU64, Ordering};
use crate::task::sync::{Mutex, MutexGuard};
use std::ops::{Deref, DerefMut};
use tokio::time::Instant;

/// 任何 schedule 集合或 record 状态的可变访问都会推进它。进程内所有 `CronRuntime` 共用同一个实例：多个 runtime 并存时互相多失效几次缓存，不会漏失效。
#[derive(Default)]
pub(super) struct EpochCache {
    epoch: AtomicU64,
    slot: Mutex<Option<(u64, Option<Instant>)>>,
}

impl EpochCache {
    pub fn bump(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }

    /// 最近一次全量扫描得到的最早 due。epoch 未变说明没有 record 或集合发生过写入，结果仍然有效；epoch 在扫描前读取，扫描期间的并发写入会让缓存在下一次读取时失效。
    pub fn earliest(&self, scan: impl FnOnce() -> Option<Instant>) -> Option<Instant> {
        let epoch = self.epoch.load(Ordering::Acquire);
        let mut slot = self.slot.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((cached, earliest)) = *slot {
            if cached == epoch {
                return earliest;
            }
        }
        let earliest = scan();
        *slot = Some((epoch, earliest));
        earliest
    }
}

/// 只有经 `DerefMut` 取过可变引用才在释放时推进 epoch，只读访问不会使扫描缓存失效。
pub(super) struct Tracked<'a, T> {
    guard: MutexGuard<'a, T>,
    epoch: &'a EpochCache,
    dirty: bool,
}

impl<'a, T> Tracked<'a, T> {
    pub fn new(guard: MutexGuard<'a, T>, epoch: &'a EpochCache) -> Self {
        Self {
            guard,
            epoch,
            dirty: false,
        }
    }
}

impl<T> Deref for Tracked<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> DerefMut for Tracked<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.dirty = true;
        &mut self.guard
    }
}

impl<T> Drop for Tracked<'_, T> {
    fn drop(&mut self) {
        if self.dirty {
            self.epoch.bump();
        }
    }
}
