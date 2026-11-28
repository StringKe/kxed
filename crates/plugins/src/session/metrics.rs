use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// 会话存储后端的操作类型，对应 `kxed_session_backend_error_total` 指标的 `operation` 标签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionBackendOperation {
    /// 新建会话记录。
    Create,
    /// 覆盖保存已有会话记录。
    Save,
    /// 读取会话记录。
    Load,
    /// 删除会话记录。
    Delete,
    /// 获取 [`crate::session::session_block`] 会话锁租约。
    Lease,
    /// 释放 [`crate::session::session_block`] 会话锁租约。
    Release,
}

const OPERATIONS: usize = 6;

impl SessionBackendOperation {
    /// 全部操作变体的有序列表。
    pub const ALL: [Self; OPERATIONS] = [
        Self::Create,
        Self::Save,
        Self::Load,
        Self::Delete,
        Self::Lease,
        Self::Release,
    ];

    /// 返回指标标签使用的英文短名。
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

#[derive(Clone, Debug, Default)]
pub(crate) struct EvictionCounters {
    pub(crate) authenticated: Arc<AtomicU64>,
    pub(crate) anonymous: Arc<AtomicU64>,
}

/// [`crate::session::SessionPlugin`] 发布到 `AppState` 的会话容量淘汰、记录超限拒绝与后端错误计数器。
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

    /// 指定后端操作返回错误或超时的累计次数（不含记录超限拒绝）。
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

    /// 内存后端已登录池因容量上限淘汰的累计会话数；非内存后端恒为 0。
    pub fn evict_total(&self) -> u64 {
        self.evictions.authenticated.load(Ordering::Relaxed)
    }

    /// 内存后端匿名池因容量上限淘汰的累计会话数；非内存后端恒为 0。
    pub fn anonymous_evict_total(&self) -> u64 {
        self.evictions.anonymous.load(Ordering::Relaxed)
    }

    /// 写入时因超过 `session.max_record_bytes` 被拒绝的累计次数（`operation="write"`）。
    pub fn record_write_reject_total(&self) -> u64 {
        self.rejects.write.load(Ordering::Relaxed)
    }

    /// 读取时因原始字节超过 `session.max_record_bytes` 被清理并按不存在处理的累计次数（`operation="load"`）。
    pub fn record_load_reject_total(&self) -> u64 {
        self.rejects.load.load(Ordering::Relaxed)
    }

    /// 进程内 [`crate::session::SqlSessionStore`] 新建会话前顺带清理过期行失败但新会话仍写入成功的累计次数。
    pub fn sweep_failure_total() -> u64 {
        SWEEP_FAILURES.load(Ordering::Relaxed)
    }

    /// 渲染当前计数器的 Prometheus 文本格式指标。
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

    /// 渲染零值基线的 Prometheus 文本格式指标。
    pub fn idle_metrics() -> String {
        render(0, 0, 0, 0, [0; OPERATIONS])
    }
}

static SWEEP_FAILURES: AtomicU64 = AtomicU64::new(0);

#[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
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
