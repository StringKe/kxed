use kxed_core::plugin::PluginError;
use kxed_core::{ProcessLocalSurface, ProcessTopology};
use std::fmt::Write as _;

const DEGRADED_GAUGE: &str = "kxed_cache_degraded";

/// 由构造入口决定：`CachePlugin::new()` 是进程内 moka，`CachePlugin::redis()` 全集群共享。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheLocality {
    ProcessLocal,
    Shared,
}

/// 进程内 cache 在 N>1 下每个进程各存一份，命中率按进程数摊薄，一个进程上的失效也到不了其他进程。
/// 启动时已在集群里就拒绝启动；运行期才被远端加入只写 warn 并置 gauge，不摘 readiness，
/// 否则集群刚组成时全部进程会同时 unready。
#[derive(Clone, Debug)]
pub struct CacheScope {
    locality: CacheLocality,
    topology: ProcessTopology,
}

impl CacheScope {
    pub fn locality(&self) -> CacheLocality {
        self.locality
    }

    /// 本进程是否与其他进程组成集群；运行期被远端成员加入后随之变为 true。
    pub fn clustered(&self) -> bool {
        self.topology.is_clustered()
    }

    /// 是否由 `fabric.allow_process_local` 列出 `cache` 显式承认进程内语义。
    pub fn acknowledged(&self) -> bool {
        self.topology
            .acknowledges_process_local(ProcessLocalSurface::Cache)
    }

    pub fn is_degraded(&self) -> bool {
        self.clustered() && self.degrades_in_cluster()
    }

    fn degrades_in_cluster(&self) -> bool {
        !self.acknowledged() && self.locality == CacheLocality::ProcessLocal
    }

    pub(crate) fn evaluate(
        topology: &ProcessTopology,
        locality: CacheLocality,
    ) -> Result<Self, PluginError> {
        let scope = Self {
            locality,
            topology: topology.clone(),
        };
        if scope.degrades_in_cluster() {
            if topology.is_clustered() {
                return Err(PluginError::message(
                    "cache: this process starts as part of a cluster but `CachePlugin::new()` is a process-local moka cache; \
                     every process would keep its own copy and an invalidation on one process never reaches the others. \
                     Use `CachePlugin::redis()` for a cluster-wide cache, or set `fabric.allow_process_local = [\"cache\"]` \
                     to record that a per-process cache is intended.",
                ));
            }
            topology.when_clustered(warn_degraded);
        }
        Ok(scope)
    }

    /// `kxed_cache_degraded`：运行期才进入集群的未承认进程内 cache 为 1。
    pub fn render_metrics(&self) -> String {
        render(self.is_degraded())
    }

    pub fn idle_metrics() -> String {
        render(false)
    }
}

fn render(degraded: bool) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "# HELP {DEGRADED_GAUGE} 1 when this process joined a cluster after start while the cache is process-local and unacknowledged.");
    let _ = writeln!(output, "# TYPE {DEGRADED_GAUGE} gauge");
    let _ = writeln!(output, "{DEGRADED_GAUGE} {}", u8::from(degraded));
    output
}

fn warn_degraded() {
    tracing::warn!(
        "cache: this process joined a cluster but the `cache` plugin is a process-local moka cache; every process keeps \
         its own copy, so the hit rate is divided by the process count and an invalidation on one process never reaches \
         the others. Switch to `CachePlugin::redis()`, or set `fabric.allow_process_local = [\"cache\"]` to record \
         that a per-process cache is intended."
    );
}
