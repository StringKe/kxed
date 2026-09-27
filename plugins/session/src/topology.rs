use crate::SessionConfig;
use kxed_core::ProcessTopology;

/// store 的作用域由构造 `SessionPlugin` 的入口决定，不靠类型名字符串猜。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStoreLocality {
    /// `SessionPlugin::new()` 的 MokaStore 只在本进程内存里。
    ProcessLocal,
    /// `SessionPlugin::redis()` 的 RedisStore 全集群可读。
    Shared,
    /// `SessionPlugin::with_backend()` 的作用域由调用方决定，框架不做判定。
    CallerDefined,
}

/// N>1 下进程内 session 的可观测判定：请求落到别的进程就读不到 session。
/// warn 与这份 report 出自同一判据，调用方读状态即可，不必去抓日志。
#[derive(Clone, Debug)]
pub struct SessionStoreScope {
    locality: SessionStoreLocality,
    topology: ProcessTopology,
    acknowledged: bool,
}

impl SessionStoreScope {
    pub fn locality(&self) -> SessionStoreLocality {
        self.locality
    }

    /// 本进程是否与其他进程组成集群；运行期被远端成员加入后随之变为 true。
    pub fn clustered(&self) -> bool {
        self.topology.is_clustered()
    }

    /// 是否由 `session.allow_process_local_in_cluster` 显式承认进程内语义。
    pub fn acknowledged(&self) -> bool {
        self.acknowledged
    }

    /// 只有确定是进程内 store 才判降级；`CallerDefined` 的作用域框架不知道，保持沉默。
    pub fn is_degraded(&self) -> bool {
        self.clustered() && self.degrades_in_cluster()
    }

    fn degrades_in_cluster(&self) -> bool {
        !self.acknowledged && matches!(self.locality, SessionStoreLocality::ProcessLocal)
    }

    pub(crate) fn evaluate(
        topology: &ProcessTopology,
        locality: SessionStoreLocality,
        config: &SessionConfig,
    ) -> Self {
        let scope = Self {
            locality,
            topology: topology.clone(),
            acknowledged: config.allow_process_local_in_cluster,
        };
        if scope.degrades_in_cluster() {
            topology.when_clustered(warn_degraded);
        }
        scope
    }
}

fn warn_degraded() {
    tracing::warn!(
        "session: this process is part of a cluster but the session store is \
         process-local (`SessionPlugin::new()` keeps records in an in-process MokaStore); \
         a client whose next request lands on another process is handed an empty session, \
         and a restart drops every session the process held. Either switch to a \
         cluster-wide store (`SessionPlugin::redis()`, or `SessionPlugin::with_backend` with \
         a shared backend), or set `session.allow_process_local_in_cluster = true` to \
         record that per-process sessions are intended."
    );
}
