use std::fmt::{Debug, Formatter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

type ClusteredHook = Box<dyn FnOnce() + Send>;

/// 本进程是否与其他进程组成集群。plugin 不能依赖 kxed-fabric，进程内状态（Session store、
/// 本地 Cache）要在 N>1 下自我诊断就只能读这份由 facade 注入的 framework state。
/// seeds 为空的进程可能在运行期被别人当 seed 加入，所以它是只升不降的 latch 而不是启动快照。
#[derive(Clone, Default)]
pub struct ProcessTopology {
    latch: Arc<Latch>,
}

#[derive(Default)]
struct Latch {
    clustered: AtomicBool,
    hooks: Mutex<Vec<ClusteredHook>>,
}

impl ProcessTopology {
    pub fn single_process() -> Self {
        Self::default()
    }

    pub fn cluster() -> Self {
        let topology = Self::default();
        topology.latch.clustered.store(true, Ordering::Release);
        topology
    }

    pub fn is_clustered(&self) -> bool {
        self.latch.clustered.load(Ordering::Acquire)
    }

    /// 对端离开后不回落：否则同一份进程内数据的降级判定会随 membership 抖动来回翻。
    pub fn mark_clustered(&self) {
        let hooks = {
            let mut hooks = self.hooks();
            if self.latch.clustered.swap(true, Ordering::AcqRel) {
                return;
            }
            std::mem::take(&mut *hooks)
        };
        hooks.into_iter().for_each(|hook| hook());
    }

    /// 已经 clustered 时立即执行，否则在 latch 翻转时执行一次；进程内 store 据此只写一条诊断。
    pub fn when_clustered(&self, hook: impl FnOnce() + Send + 'static) {
        {
            let mut hooks = self.hooks();
            if !self.is_clustered() {
                hooks.push(Box::new(hook));
                return;
            }
        }
        hook();
    }

    fn hooks(&self) -> std::sync::MutexGuard<'_, Vec<ClusteredHook>> {
        self.latch
            .hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Debug for ProcessTopology {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProcessTopology")
            .field("clustered", &self.is_clustered())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn the_latch_is_shared_by_clones_and_never_reverts() {
        let topology = ProcessTopology::single_process();
        let observer = topology.clone();
        assert!(!observer.is_clustered());
        topology.mark_clustered();
        topology.mark_clustered();
        assert!(observer.is_clustered());
        assert!(ProcessTopology::cluster().is_clustered());
    }

    #[test]
    fn a_hook_runs_exactly_once_whether_registered_before_or_after_the_latch() {
        let calls = Arc::new(AtomicUsize::new(0));
        let topology = ProcessTopology::single_process();
        let counter = calls.clone();
        topology.when_clustered(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        topology.mark_clustered();
        topology.mark_clustered();
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        let counter = calls.clone();
        topology.when_clustered(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }
}
