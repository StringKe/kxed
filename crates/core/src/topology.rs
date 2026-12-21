use crate::plugin::PluginError;
use crate::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use crate::sync::Mutex;
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

type ClusteredHook = Box<dyn FnOnce() + Send>;

/// 本进程是否与其他进程组成集群。plugin 不能依赖 `kxed-runtime::fabric`，进程内状态（Session store、本地 Cache）要在 N>1 下自我诊断就只能读这份由 facade 注入的 framework state。
/// seeds 为空的进程可能在运行期被别人当 seed 加入，所以它是只升不降的 latch 而不是启动快照。
#[derive(Clone, Default)]
pub struct ProcessTopology {
    latch: Arc<Latch>,
}

#[derive(Default)]
struct Latch {
    clustered: AtomicBool,
    process_local: AtomicU16,
    hooks: Mutex<Vec<ClusteredHook>>,
}

/// N>1 下默认拒绝启动的进程内实现面；运维经 `fabric.allow_process_local` 显式承认后才放行。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProcessLocalSurface {
    Session,
    Cache,
    RateLimit,
    TaskStorage,
    Search,
    Auth,
    ObjectStore,
    ReliablePush,
    Ledger,
    StateMachine,
    BatchIngest,
    Identity,
}

impl ProcessLocalSurface {
    pub const ALL: [Self; 12] = [
        Self::Session,
        Self::Cache,
        Self::RateLimit,
        Self::TaskStorage,
        Self::Search,
        Self::Auth,
        Self::ObjectStore,
        Self::ReliablePush,
        Self::Ledger,
        Self::StateMachine,
        Self::BatchIngest,
        Self::Identity,
    ];

    /// 配置里的写法。
    pub const fn name(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Cache => "cache",
            Self::RateLimit => "rate_limit",
            Self::TaskStorage => "task_storage",
            Self::Search => "search",
            Self::Auth => "auth",
            Self::ObjectStore => "object_store",
            Self::ReliablePush => "reliable_push",
            Self::Ledger => "ledger",
            Self::StateMachine => "state_machine",
            Self::BatchIngest => "batch_ingest",
            Self::Identity => "identity",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|surface| surface.name() == name)
    }

    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// plugin 选用的一个进程内实现面；`reason` 说明后果与出路，拒绝启动时原样给运维。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessLocalUse {
    pub surface: ProcessLocalSurface,
    pub reason: String,
}

impl ProcessLocalUse {
    pub fn new(surface: ProcessLocalSurface, reason: impl Into<String>) -> Self {
        Self {
            surface,
            reason: reason.into(),
        }
    }
}

impl ProcessTopology {
    /// 启动时已在集群里、又没经 `fabric.allow_process_local` 承认的面拒绝启动；
    /// plugin 的 build/start 与 `config check` 预检共用这一判定。
    pub fn check_process_local(&self, uses: &[ProcessLocalUse]) -> Result<(), PluginError> {
        let denied: Vec<_> = uses
            .iter()
            .filter(|used| !self.allows_process_local(used.surface))
            .map(|used| {
                format!(
                    "{}: this process starts as part of a cluster but {}",
                    used.surface.name(),
                    used.reason
                )
            })
            .collect();
        if denied.is_empty() {
            Ok(())
        } else {
            Err(PluginError::config(denied.join("; ")))
        }
    }

    /// 由 facade 按 `fabric.allow_process_local` 在启动前写入，之后只读。
    pub fn allow_process_local(&self, surface: ProcessLocalSurface) {
        self.latch
            .process_local
            .fetch_or(surface.bit(), Ordering::AcqRel);
    }

    /// 单进程恒为 true；集群下只有被显式承认的面返回 true。
    pub fn allows_process_local(&self, surface: ProcessLocalSurface) -> bool {
        !self.is_clustered()
            || self.latch.process_local.load(Ordering::Acquire) & surface.bit() != 0
    }

    /// 是否被显式承认，与当前是否集群无关；进程内 store 在 latch 翻转前据此决定是否预先拒绝。
    pub fn acknowledges_process_local(&self, surface: ProcessLocalSurface) -> bool {
        self.latch.process_local.load(Ordering::Acquire) & surface.bit() != 0
    }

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
            let mut hooks = self.latch.hooks.lock();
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
            let mut hooks = self.latch.hooks.lock();
            if !self.is_clustered() {
                hooks.push(Box::new(hook));
                return;
            }
        }
        hook();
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

#[cfg(all(test, not(kxed_loom)))]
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
    fn process_local_surfaces_need_acknowledgement_only_in_a_cluster() {
        let topology = ProcessTopology::single_process();
        assert!(topology.allows_process_local(ProcessLocalSurface::Session));
        topology.mark_clustered();
        assert!(!topology.allows_process_local(ProcessLocalSurface::Session));
        topology.allow_process_local(ProcessLocalSurface::Session);
        assert!(topology.allows_process_local(ProcessLocalSurface::Session));
        assert!(!topology.allows_process_local(ProcessLocalSurface::Cache));
        for surface in ProcessLocalSurface::ALL {
            assert_eq!(ProcessLocalSurface::parse(surface.name()), Some(surface));
        }
        assert_eq!(ProcessLocalSurface::parse("sessions"), None);
    }

    #[test]
    fn only_unacknowledged_surfaces_of_a_clustered_process_are_refused() {
        let uses = [
            ProcessLocalUse::new(ProcessLocalSurface::Cache, "the cache is per process"),
            ProcessLocalUse::new(ProcessLocalSurface::Session, "sessions are per process"),
        ];
        assert!(ProcessTopology::single_process()
            .check_process_local(&uses)
            .is_ok());
        let topology = ProcessTopology::cluster();
        topology.allow_process_local(ProcessLocalSurface::Session);
        let error = topology.check_process_local(&uses).unwrap_err().to_string();
        assert!(
            error.contains(
                "cache: this process starts as part of a cluster but the cache is per process"
            ),
            "{error}"
        );
        assert!(!error.contains("session"), "{error}");
        topology.allow_process_local(ProcessLocalSurface::Cache);
        assert!(topology.check_process_local(&uses).is_ok());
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

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::*;
    use crate::sync::atomic::AtomicUsize;
    use loom::sync::Arc;
    use loom::thread;

    /// 注册与翻转并发：hook 要么在翻转前入队被取走，要么看到 clustered 后立即执行，不丢不重。
    #[test]
    fn a_hook_registered_during_the_flip_runs_exactly_once() {
        loom::model(|| {
            let topology = ProcessTopology::single_process();
            let calls = Arc::new(AtomicUsize::new(0));
            let registrar = {
                let topology = topology.clone();
                let calls = calls.clone();
                thread::spawn(move || {
                    topology.when_clustered(move || {
                        calls.fetch_add(1, Ordering::AcqRel);
                    });
                })
            };
            let flipper = {
                let topology = topology.clone();
                thread::spawn(move || topology.mark_clustered())
            };
            registrar.join().unwrap();
            flipper.join().unwrap();
            assert_eq!(calls.load(Ordering::Acquire), 1);
            assert!(topology.is_clustered());
        });
    }

    /// 两个 hook 与翻转三方并发：每个 hook 恰好执行一次，总次数为 2。
    #[test]
    fn both_hooks_run_once_when_registered_alongside_the_flip() {
        loom::model(|| {
            let topology = ProcessTopology::single_process();
            let calls = Arc::new(AtomicUsize::new(0));
            let register = |topology: ProcessTopology, calls: Arc<AtomicUsize>| {
                thread::spawn(move || {
                    topology.when_clustered(move || {
                        calls.fetch_add(1, Ordering::AcqRel);
                    });
                })
            };
            let first = register(topology.clone(), calls.clone());
            let second = register(topology.clone(), calls.clone());
            let flipper = {
                let topology = topology.clone();
                thread::spawn(move || topology.mark_clustered())
            };
            first.join().unwrap();
            second.join().unwrap();
            flipper.join().unwrap();
            assert_eq!(calls.load(Ordering::Acquire), 2);
            assert!(topology.is_clustered());
        });
    }
}
