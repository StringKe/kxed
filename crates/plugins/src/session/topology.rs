use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::fmt::Write as _;

const DEGRADED_GAUGE: &str = "kxed_session_store_degraded";

/// 会话存储的数据可见域。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStoreLocality {
    /// 仅当前进程可见（内存后端或内存 SQLite 数据库）。
    ProcessLocal,
    /// 跨集群实例共享（Redis 或共享 SQL 数据库）。
    Shared,
    /// 由 [`crate::session::SessionPlugin::backend`] 的调用方自行定义，插件不做拓扑判定。
    CallerDefined,
}

/// 会话存储的部署拓扑与集群降级状态。
/// 启动期处于未显式承认的多实例集群时进程内存储直接拒绝启动；运行期动态加入集群时输出告警并置 `kxed_session_store_degraded` 指标为 1，不摘除就绪探针。
#[derive(Clone, Debug)]
pub struct SessionStoreScope {
    locality: SessionStoreLocality,
    topology: ProcessTopology,
}

impl SessionStoreScope {
    /// 返回存储后端的可见域分类。
    pub fn locality(&self) -> SessionStoreLocality {
        self.locality
    }

    /// 当前进程是否已处于多实例集群模式。
    pub fn is_clustered(&self) -> bool {
        self.topology.is_clustered()
    }

    /// 是否已在 `fabric.allow_process_local` 中显式列出 `session` 承认进程内存储语义。
    pub fn is_acknowledged(&self) -> bool {
        self.topology
            .acknowledges_process_local(ProcessLocalSurface::Session)
    }

    /// 当前是否处于未承认进程内存储却在运行期加入了集群的降级状态。
    pub fn is_degraded(&self) -> bool {
        self.is_clustered() && self.degrades_in_cluster()
    }

    fn degrades_in_cluster(&self) -> bool {
        !self.is_acknowledged() && matches!(self.locality, SessionStoreLocality::ProcessLocal)
    }

    pub(crate) fn evaluate(topology: &ProcessTopology, locality: SessionStoreLocality) -> Self {
        let scope = Self {
            locality,
            topology: topology.clone(),
        };
        if scope.degrades_in_cluster() && !topology.is_clustered() {
            topology.when_clustered(warn_degraded);
        }
        scope
    }

    /// 渲染 `kxed_session_store_degraded` 的 Prometheus 文本格式指标。
    pub fn render_metrics(&self) -> String {
        render(self.is_degraded())
    }

    /// 渲染未降级基线的 Prometheus 文本格式指标。
    pub fn idle_metrics() -> String {
        render(false)
    }
}

fn render(degraded: bool) -> String {
    let mut output = String::new();
    let _ = writeln!(
        output,
        "# HELP {DEGRADED_GAUGE} 1 when this process joined a cluster after start while the session store is process-local and unacknowledged."
    );
    let _ = writeln!(output, "# TYPE {DEGRADED_GAUGE} gauge");
    let _ = writeln!(output, "{DEGRADED_GAUGE} {}", u8::from(degraded));
    output
}

pub(crate) fn process_local_use(locality: SessionStoreLocality) -> Vec<ProcessLocalUse> {
    if locality != SessionStoreLocality::ProcessLocal {
        return Vec::new();
    }
    vec![ProcessLocalUse::new(
        ProcessLocalSurface::Session,
        format!(
            "the session store is process-local (the memory backend or an in-memory SQLite database); a client \
             whose next request lands on another process would be handed an empty session. {REMEDY}"
        ),
    )]
}

const REMEDY: &str = "Set session.backend = \"redis\" with RedisPlugin and redis.url (kxed feature `session-redis`), \
     set session.backend = \"database\" with SeaOrmPlugin on a shared database, or set \
     `fabric.allow_process_local = [\"session\"]` to record that per-process sessions are intended.";

fn warn_degraded() {
    tracing::warn!(
        "session: this process joined a cluster but the session store is process-local (the memory backend or an \
         in-memory SQLite database); a client whose next request lands on another process is handed an empty \
         session, and a restart drops every session the process held. {REMEDY}"
    );
}
