use crate::CacheConfig;
use kxed_core::ProcessTopology;

/// moka cache 只活在本进程，N>1 时同一个 key 在每个进程各存一份，命中率按进程数摊薄，
/// 一个进程上的失效也到不了其他进程。warn 与这份 report 出自同一判据，
/// 调用方读状态就能判定降级，不必去抓日志。
#[derive(Clone, Debug)]
pub struct CacheScope {
    topology: ProcessTopology,
    acknowledged: bool,
}

impl CacheScope {
    /// 本进程是否与其他进程组成集群；运行期被远端成员加入后随之变为 true。
    pub fn clustered(&self) -> bool {
        self.topology.is_clustered()
    }

    /// 是否由 `cache.allow_process_local_in_cluster` 显式承认进程内语义。
    pub fn acknowledged(&self) -> bool {
        self.acknowledged
    }

    /// 集群里跑进程内 cache 且没有显式承认，就是静默的每进程状态。
    pub fn is_degraded(&self) -> bool {
        self.clustered() && !self.acknowledged
    }

    pub(crate) fn evaluate(topology: &ProcessTopology, config: &CacheConfig) -> Self {
        let acknowledged = config.allow_process_local_in_cluster;
        if !acknowledged {
            topology.when_clustered(warn_degraded);
        }
        Self {
            topology: topology.clone(),
            acknowledged,
        }
    }
}

fn warn_degraded() {
    tracing::warn!(
        "cache: this process is part of a cluster but the `cache` plugin is a \
         process-local moka cache; every process keeps its own copy, so the hit rate is \
         divided by the process count and an invalidation on one process never reaches \
         the others. Either put the cached data behind a cluster-wide store (for example \
         the redis plugin), or set `cache.allow_process_local_in_cluster = true` to record \
         that a per-process cache is intended."
    );
}
