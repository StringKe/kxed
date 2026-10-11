use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::fmt::Write as _;

const DEGRADED_GAUGE: &str = "kxed_session_store_degraded";

/// store 的作用域由构造 `SessionPlugin` 的入口决定，不靠类型名字符串猜。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStoreLocality {
    /// memory 后端的 MokaStore 与内存 SQLite 只在本进程内存里。
    ProcessLocal,
    /// Redis 后端与数据库后端（`session.backend = "database"`、`SessionPlugin::database`、`SessionPlugin::sql`）的共享库全集群可读。
    Shared,
    /// `SessionPlugin::backend()` 的作用域由调用方决定，框架不做判定。
    CallerDefined,
}

/// N>1 下进程内 session 让落到别的进程的请求读不到 session。启动时已在集群里就拒绝启动；
/// 运行期才被远端加入只写 warn 并置 gauge，不摘 readiness，否则集群刚组成时全部进程同时 unready。
#[derive(Clone, Debug)]
pub struct SessionStoreScope {
    locality: SessionStoreLocality,
    topology: ProcessTopology,
}

impl SessionStoreScope {
    pub fn locality(&self) -> SessionStoreLocality {
        self.locality
    }

    /// 本进程是否与其他进程组成集群；运行期被远端成员加入后随之变为 true。
    pub fn clustered(&self) -> bool {
        self.topology.is_clustered()
    }

    /// 是否由 `fabric.allow_process_local` 列出 `session` 显式承认进程内语义。
    pub fn acknowledged(&self) -> bool {
        self.topology
            .acknowledges_process_local(ProcessLocalSurface::Session)
    }

    /// 只有确定是进程内 store 才判降级；`CallerDefined` 的作用域框架不知道，保持沉默。
    pub fn is_degraded(&self) -> bool {
        self.clustered() && self.degrades_in_cluster()
    }

    fn degrades_in_cluster(&self) -> bool {
        !self.acknowledged() && matches!(self.locality, SessionStoreLocality::ProcessLocal)
    }

    /// 启动时已在集群里的拒绝由 [`ProcessTopology::check_process_local`] 先行判定，这里只登记运行期加入的告警。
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

    /// `kxed_session_store_degraded`：运行期才进入集群的未承认进程内 store 为 1。
    pub fn render_metrics(&self) -> String {
        render(self.is_degraded())
    }

    pub fn idle_metrics() -> String {
        render(false)
    }
}

fn render(degraded: bool) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "# HELP {DEGRADED_GAUGE} 1 when this process joined a cluster after start while the session store is process-local and unacknowledged.");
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

const REMEDY: &str ="Register RedisPlugin with redis.url (kxed feature `session-redis`) so session.backend = \"auto\" \
     selects Redis, set session.backend = \"database\" with SeaOrmPlugin on a shared database, or set \
     `fabric.allow_process_local = [\"session\"]` to record that per-process sessions are intended.";

fn warn_degraded() {
    tracing::warn!(
        "session: this process joined a cluster but the session store is process-local (the memory backend or an \
         in-memory SQLite database); a client whose next request lands on another process is handed an empty \
         session, and a restart drops every session the process held. {REMEDY}"
    );
}
