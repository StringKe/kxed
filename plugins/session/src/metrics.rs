use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// 内置 memory backend 两个池的容量淘汰计数；其他 backend 保持为 0。
#[derive(Clone, Debug, Default)]
pub(crate) struct EvictionCounters {
    pub(crate) authenticated: Arc<AtomicU64>,
    pub(crate) anonymous: Arc<AtomicU64>,
}

/// `SessionPlugin` 的淘汰与 record 超限计数，plugin start 时发布到 `AppState`。
#[derive(Clone, Debug, Default)]
pub struct SessionMetrics {
    evicted: EvictionCounters,
    rejects: Arc<RecordRejects>,
}

#[derive(Debug, Default)]
struct RecordRejects {
    write: AtomicU64,
    load: AtomicU64,
}

impl SessionMetrics {
    pub(crate) fn new(evicted: EvictionCounters) -> Self {
        Self {
            evicted,
            rejects: Arc::default(),
        }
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
    pub fn evicted(&self) -> u64 {
        self.evicted.authenticated.load(Ordering::Relaxed)
    }

    /// 内置 memory backend 的匿名池因容量淘汰的 session 数；其他 backend 恒为 0。
    pub fn anonymous_evicted(&self) -> u64 {
        self.evicted.anonymous.load(Ordering::Relaxed)
    }

    /// create 或 save 时 record 超过 `session.max_record_bytes` 被拒绝的次数。
    pub fn record_write_rejects(&self) -> u64 {
        self.rejects.write.load(Ordering::Relaxed)
    }

    /// backend 按原始字节报告超限 record、被删除并按不存在处理的次数。
    pub fn record_load_rejects(&self) -> u64 {
        self.rejects.load.load(Ordering::Relaxed)
    }

    pub fn render_metrics(&self) -> String {
        render(
            self.evicted(),
            self.anonymous_evicted(),
            self.record_write_rejects(),
            self.record_load_rejects(),
        )
    }

    pub fn idle_metrics() -> String {
        render(0, 0, 0, 0)
    }
}

fn render(evicted: u64, anonymous: u64, write: u64, load: u64) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "# TYPE kxed_session_evicted_total counter");
    let _ = writeln!(output, "kxed_session_evicted_total {evicted}");
    let _ = writeln!(
        output,
        "# TYPE kxed_session_anonymous_evicted_total counter"
    );
    let _ = writeln!(output, "kxed_session_anonymous_evicted_total {anonymous}");
    let _ = writeln!(output, "# TYPE kxed_session_record_reject_total counter");
    let _ = writeln!(
        output,
        "kxed_session_record_reject_total{{op=\"write\"}} {write}"
    );
    let _ = writeln!(
        output,
        "kxed_session_record_reject_total{{op=\"load\"}} {load}"
    );
    output
}
