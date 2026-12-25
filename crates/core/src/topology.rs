use crate::plugin::PluginError;
use crate::sync::Mutex;
use crate::sync::atomic::{AtomicBool, AtomicU16, Ordering};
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
    multi_process: AtomicBool,
    process_local: AtomicU16,
    hooks: Mutex<Vec<ClusteredHook>>,
}

/// N>1（Fabric 集群、显式 `server.multi_process` 或拆分 `web`/`worker` 角色）下默认拒绝启动的进程内实现面；运维经 `fabric.allow_process_local` 显式承认后才放行。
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
    DomainEvents,
}

impl ProcessLocalSurface {
    pub const ALL: [Self; 13] = [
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
        Self::DomainEvents,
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
            Self::DomainEvents => "domain_events",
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
    /// 启动时处于集群或多进程/拆分角色拓扑、又没经 `fabric.allow_process_local` 承认的面拒绝启动；plugin 的 build/start 与 `config check` 预检共用这一判定。
    pub fn check_process_local(&self, uses: &[ProcessLocalUse]) -> Result<(), PluginError> {
        let clustered = self.is_clustered();
        let denied: Vec<_> = uses
            .iter()
            .filter(|used| !self.allows_process_local(used.surface))
            .map(|used| format_denied(clustered, used))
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

    /// 单进程恒为 true；集群或多进程/拆分角色下只有被显式承认的面返回 true。
    pub fn allows_process_local(&self, surface: ProcessLocalSurface) -> bool {
        !self.is_multi_process() || self.acknowledges_process_local(surface)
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

    /// 构造非 Fabric 集群的多进程拓扑（如 ALB 多副本或 `web`/`worker` 拆分部署）。
    pub fn multi_process() -> Self {
        let topology = Self::default();
        topology.latch.multi_process.store(true, Ordering::Release);
        topology
    }

    pub fn is_clustered(&self) -> bool {
        self.latch.clustered.load(Ordering::Acquire)
    }

    /// 标记本进程运行在多进程或拆分角色部署中；只升不降，不影响 `is_clustered()` 的 Fabric 集群语义。
    pub fn mark_multi_process(&self) {
        self.latch.multi_process.store(true, Ordering::Release);
    }

    /// 是否处于多进程拓扑：Fabric 集群、显式 `server.multi_process` 或拆分 `web`/`worker` 角色均返回 `true`。
    pub fn is_multi_process(&self) -> bool {
        self.is_clustered() || self.latch.multi_process.load(Ordering::Acquire)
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
            .field("multi_process", &self.is_multi_process())
            .finish()
    }
}

fn format_denied(clustered: bool, used: &ProcessLocalUse) -> String {
    let (surface, reason) = (used.surface.name(), used.reason.as_str());
    if clustered {
        return format!("{surface}: this process starts as part of a cluster but {reason}");
    }
    let prefix = "this process runs in multi-process or split-role mode (server.multi_process / server.role != all)";
    if reason.contains("fabric.allow_process_local") {
        format!("{surface}: {prefix} but {reason}")
    } else {
        format!(
            "{surface}: {prefix} but {reason}; switch to a shared backend or set fabric.allow_process_local = [\"{surface}\"]"
        )
    }
}

#[cfg(all(test, not(kxed_loom)))]
mod tests {
    use super::{ProcessLocalSurface as S, *};
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn the_latch_is_shared_by_clones_and_never_reverts() {
        let t = ProcessTopology::single_process();
        let obs = t.clone();
        assert!(!obs.is_clustered() && !obs.is_multi_process());
        t.mark_multi_process();
        assert!(!obs.is_clustered() && obs.is_multi_process());
        t.mark_clustered();
        t.mark_clustered();
        assert!(obs.is_clustered() && obs.is_multi_process());
        let (c, m) = (ProcessTopology::cluster(), ProcessTopology::multi_process());
        assert!(c.is_clustered() && c.is_multi_process());
        assert!(!m.is_clustered() && m.is_multi_process());
    }

    #[test]
    fn process_local_surfaces_need_acknowledgement_only_in_a_cluster() {
        let t = ProcessTopology::single_process();
        assert!(t.allows_process_local(S::Session));
        t.mark_clustered();
        assert!(!t.allows_process_local(S::Session));
        t.allow_process_local(S::Session);
        assert!(t.allows_process_local(S::Session) && !t.allows_process_local(S::Cache));
        for surface in S::ALL {
            assert_eq!(S::parse(surface.name()), Some(surface));
        }
        assert_eq!(S::parse("sessions"), None);
    }

    #[test]
    fn only_unacknowledged_surfaces_of_a_clustered_or_multi_process_node_are_refused() {
        let uses = [
            ProcessLocalUse::new(S::Cache, "the cache is per process"),
            ProcessLocalUse::new(
                S::DomainEvents,
                "outbox is in memory; set fabric.allow_process_local = [\"domain_events\"]",
            ),
        ];
        let single = ProcessTopology::single_process();
        assert!(single.check_process_local(&uses).is_ok());

        let c = ProcessTopology::cluster();
        c.allow_process_local(S::DomainEvents);
        let err = c.check_process_local(&uses).unwrap_err().to_string();
        let want = "cache: this process starts as part of a cluster but the cache is per process";
        assert!(
            err.contains(want) && !err.contains("domain_events"),
            "{err}"
        );
        c.allow_process_local(S::Cache);
        assert!(c.check_process_local(&uses).is_ok());

        let m = ProcessTopology::multi_process();
        assert!(!m.allows_process_local(S::DomainEvents));
        let err = m.check_process_local(&uses).unwrap_err().to_string();
        let mode = "this process runs in multi-process or split-role mode";
        assert!(
            err.contains(&format!("cache: {mode}"))
                && err.contains("switch to a shared backend")
                && err.contains("fabric.allow_process_local = [\"cache\"]"),
            "{err}"
        );
        assert!(err.contains(&format!("domain_events: {mode}")) && !err.contains("switch to a shared backend or set fabric.allow_process_local = [\"domain_events\"]"), "{err}");
        m.allow_process_local(S::Cache);
        m.allow_process_local(S::DomainEvents);
        assert!(m.check_process_local(&uses).is_ok());
    }

    #[test]
    fn a_hook_runs_exactly_once_whether_registered_before_or_after_the_latch() {
        let (calls, t) = (
            Arc::new(AtomicUsize::new(0)),
            ProcessTopology::single_process(),
        );
        let bump = || {
            let c = calls.clone();
            move || _ = c.fetch_add(1, Ordering::Relaxed)
        };
        t.when_clustered(bump());
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        t.mark_clustered();
        t.mark_clustered();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        t.when_clustered(bump());
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::*;
    use crate::sync::atomic::AtomicUsize;
    use loom::{sync::Arc, thread};

    fn model_concurrent_hooks(count: usize) {
        loom::model(move || {
            let (t, calls) = (
                ProcessTopology::single_process(),
                Arc::new(AtomicUsize::new(0)),
            );
            let registrars: Vec<_> = (0..count)
                .map(|_| {
                    let (t, c) = (t.clone(), calls.clone());
                    thread::spawn(move || {
                        t.when_clustered(move || _ = c.fetch_add(1, Ordering::AcqRel))
                    })
                })
                .collect();
            let f = t.clone();
            let flipper = thread::spawn(move || f.mark_clustered());
            registrars.into_iter().for_each(|r| r.join().unwrap());
            flipper.join().unwrap();
            assert_eq!(calls.load(Ordering::Acquire), count);
            assert!(t.is_clustered());
        });
    }

    #[test]
    fn a_hook_registered_during_the_flip_runs_exactly_once() {
        model_concurrent_hooks(1);
    }

    #[test]
    fn both_hooks_run_once_when_registered_alongside_the_flip() {
        model_concurrent_hooks(2);
    }
}
