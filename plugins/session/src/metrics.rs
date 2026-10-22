use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// session backend 调用的种类，即 `kxed_session_backend_error_total` 的 `operation` 标签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionBackendOperation {
    Create,
    Save,
    Load,
    Delete,
    /// `session_block` 取租约。
    Lease,
    /// `session_block` 释放租约。
    Release,
}

const OPERATIONS: usize = 6;

impl SessionBackendOperation {
    pub const ALL: [Self; OPERATIONS] = [
        Self::Create,
        Self::Save,
        Self::Load,
        Self::Delete,
        Self::Lease,
        Self::Release,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Save => "save",
            Self::Load => "load",
            Self::Delete => "delete",
            Self::Lease => "lease",
            Self::Release => "release",
        }
    }
}

/// 内置 memory backend 两个池的容量淘汰计数；其他 backend 保持为 0。
#[derive(Clone, Debug, Default)]
pub(crate) struct EvictionCounters {
    pub(crate) authenticated: Arc<AtomicU64>,
    pub(crate) anonymous: Arc<AtomicU64>,
}

/// `SessionPlugin` 的淘汰、record 超限与 backend 失败计数，plugin start 时发布到 `AppState`。
#[derive(Clone, Debug, Default)]
pub struct SessionMetrics {
    evictions: EvictionCounters,
    rejects: Arc<RecordRejects>,
    backend: Arc<[AtomicU64; OPERATIONS]>,
}

#[derive(Debug, Default)]
struct RecordRejects {
    write: AtomicU64,
    load: AtomicU64,
}

impl SessionMetrics {
    pub(crate) fn new(evictions: EvictionCounters) -> Self {
        Self {
            evictions,
            ..Self::default()
        }
    }

    pub(crate) fn backend_error(&self, operation: SessionBackendOperation) {
        self.backend[operation as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// backend 调用返回错误或超时的次数；编码与大小拒绝不计入。
    pub fn backend_error_total(&self, operation: SessionBackendOperation) -> u64 {
        self.backend[operation as usize].load(Ordering::Relaxed)
    }

    pub(crate) fn record_reject(&self, loading: bool) {
        let counter = if loading {
            &self.rejects.load
        } else {
            &self.rejects.write
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    /// 内置 memory backend 的已登录池因容量淘汰的 session 数；其他 backend 恒为 0。
    pub fn evict_total(&self) -> u64 {
        self.evictions.authenticated.load(Ordering::Relaxed)
    }

    /// 内置 memory backend 的匿名池因容量淘汰的 session 数；其他 backend 恒为 0。
    pub fn anonymous_evict_total(&self) -> u64 {
        self.evictions.anonymous.load(Ordering::Relaxed)
    }

    /// create 或 save 时 record 超过 `session.max_record_bytes` 被拒绝的次数，指标的 `operation="write"`。
    pub fn record_write_reject_total(&self) -> u64 {
        self.rejects.write.load(Ordering::Relaxed)
    }

    /// backend 按原始字节报告超限 record、被删除并按不存在处理的次数，指标的 `operation="load"`。
    pub fn record_load_reject_total(&self) -> u64 {
        self.rejects.load.load(Ordering::Relaxed)
    }

    /// 进程内 `SqlSessionStore` 在 create 前清理过期行失败、新建照常写入的次数，含 plugin 内部构造的 store。
    pub fn sweep_failure_total() -> u64 {
        SWEEP_FAILURES.load(Ordering::Relaxed)
    }

    pub fn render_metrics(&self) -> String {
        let backend =
            SessionBackendOperation::ALL.map(|operation| self.backend_error_total(operation));
        render(
            self.evict_total(),
            self.anonymous_evict_total(),
            self.record_write_reject_total(),
            self.record_load_reject_total(),
            backend,
        )
    }

    pub fn idle_metrics() -> String {
        render(0, 0, 0, 0, [0; OPERATIONS])
    }
}

static SWEEP_FAILURES: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "storage-sql")]
pub(crate) fn count_sweep_failure() {
    SWEEP_FAILURES.fetch_add(1, Ordering::Relaxed);
}

fn render(
    evictions: u64,
    anonymous: u64,
    write: u64,
    load: u64,
    backend: [u64; OPERATIONS],
) -> String {
    let mut output = String::new();
    family(
        &mut output,
        "kxed_session_evict_total",
        "Authenticated sessions evicted by the memory store capacity limit.",
    );
    let _ = writeln!(output, "kxed_session_evict_total {evictions}");
    family(
        &mut output,
        "kxed_session_anonymous_evict_total",
        "Anonymous sessions evicted by the memory store capacity limit.",
    );
    let _ = writeln!(output, "kxed_session_anonymous_evict_total {anonymous}");
    family(
        &mut output,
        "kxed_session_record_reject_total",
        "Session records rejected for exceeding session.max_record_bytes, by operation.",
    );
    let _ = writeln!(
        output,
        "kxed_session_record_reject_total{{operation=\"write\"}} {write}"
    );
    let _ = writeln!(
        output,
        "kxed_session_record_reject_total{{operation=\"load\"}} {load}"
    );
    family(
        &mut output,
        "kxed_session_backend_error_total",
        "Session store backend calls that returned an error, by operation.",
    );
    for (operation, value) in SessionBackendOperation::ALL.into_iter().zip(backend) {
        let _ = writeln!(
            output,
            "kxed_session_backend_error_total{{operation=\"{}\"}} {value}",
            operation.as_str()
        );
    }
    family(
        &mut output,
        SWEEP_FAMILY,
        "Expired session sweeps that failed while the new session was still written.",
    );
    let _ = writeln!(
        output,
        "{SWEEP_FAMILY} {}",
        SessionMetrics::sweep_failure_total()
    );
    output
}

const SWEEP_FAMILY: &str = "kxed_session_sweep_failure_total";

fn family(output: &mut String, name: &str, help: &str) {
    let _ = writeln!(output, "# HELP {name} {help}");
    let _ = writeln!(output, "# TYPE {name} counter");
}
