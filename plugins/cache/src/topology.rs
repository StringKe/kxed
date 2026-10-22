use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const DEGRADED_GAUGE: &str = "kxed_cache_degraded";
const UNKNOWN_FORMAT_COUNTER: &str = "kxed_cache_value_format_unknown_total";

/// 由 `cache.backend` 选出的后端决定：memory 是进程内 Moka，redis 全集群共享。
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
    unknown_format: Arc<AtomicU64>,
}

impl CacheScope {
    pub fn locality(&self) -> CacheLocality {
        self.locality
    }

    /// 本进程是否与其他进程组成集群；运行期被远端成员加入后随之变为 true。
    pub fn is_clustered(&self) -> bool {
        self.topology.is_clustered()
    }

    /// 是否由 `fabric.allow_process_local` 列出 `cache` 显式承认进程内语义。
    pub fn is_acknowledged(&self) -> bool {
        self.topology
            .acknowledges_process_local(ProcessLocalSurface::Cache)
    }

    pub fn is_degraded(&self) -> bool {
        self.is_clustered() && self.degrades_in_cluster()
    }

    fn degrades_in_cluster(&self) -> bool {
        !self.is_acknowledged() && self.locality == CacheLocality::ProcessLocal
    }

    /// 启动时已在集群里的拒绝由 [`ProcessTopology::check_process_local`] 先行判定，这里只登记运行期加入的告警。
    pub(crate) fn evaluate(topology: &ProcessTopology, locality: CacheLocality) -> Self {
        let scope = Self {
            locality,
            topology: topology.clone(),
            unknown_format: Arc::default(),
        };
        if scope.degrades_in_cluster() && !topology.is_clustered() {
            topology.when_clustered(warn_degraded);
        }
        scope
    }

    /// Redis 后端读到别的版本写入的值格式时累加，进程内后端始终为 0。
    #[cfg(feature = "storage-redis")]
    pub(crate) fn unknown_format(&self) -> Arc<AtomicU64> {
        self.unknown_format.clone()
    }

    /// `kxed_cache_degraded`：运行期才进入集群的未承认进程内 cache 为 1；`kxed_cache_value_format_unknown_total`：按未命中处理的未知格式值。
    pub fn render_metrics(&self) -> String {
        render(
            self.is_degraded(),
            self.unknown_format.load(Ordering::Relaxed),
        )
    }

    pub fn idle_metrics() -> String {
        render(false, 0)
    }
}

fn render(degraded: bool, unknown_format: u64) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "# HELP {DEGRADED_GAUGE} 1 when this process joined a cluster after start while the cache is process-local and unacknowledged.");
    let _ = writeln!(output, "# TYPE {DEGRADED_GAUGE} gauge");
    let _ = writeln!(output, "{DEGRADED_GAUGE} {}", u8::from(degraded));
    let _ = writeln!(output, "# HELP {UNKNOWN_FORMAT_COUNTER} Redis cache values whose format marker this version does not know, each read as a miss.");
    let _ = writeln!(output, "# TYPE {UNKNOWN_FORMAT_COUNTER} counter");
    let _ = writeln!(output, "{UNKNOWN_FORMAT_COUNTER} {unknown_format}");
    output
}

pub(crate) fn process_local_use(locality: CacheLocality) -> Vec<ProcessLocalUse> {
    if locality != CacheLocality::ProcessLocal {
        return Vec::new();
    }
    vec![ProcessLocalUse::new(
        ProcessLocalSurface::Cache,
        format!(
            "the cache backend is a process-local Moka cache; every process would keep its own copy and an \
             invalidation on one process never reaches the others. {REMEDY}"
        ),
    )]
}

const REMEDY: &str ="Set cache.backend = \"redis\" with RedisPlugin and redis.url (kxed feature `cache-redis`) \
     to use the cluster-wide Redis cache, or set `fabric.allow_process_local = [\"cache\"]` to record that a \
     per-process cache is intended.";

fn warn_degraded() {
    tracing::warn!(
        "cache: this process joined a cluster but the cache backend is a process-local Moka cache; every process keeps \
         its own copy, so the hit rate is divided by the process count and an invalidation on one process never reaches \
         the others. {REMEDY}"
    );
}
