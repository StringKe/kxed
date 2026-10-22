use std::sync::atomic::{AtomicU64, Ordering};

static FAILURES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn failures() -> u64 {
    FAILURES.load(Ordering::Relaxed)
}

/// 记录已确认有效、续期写入失败或超出预算的认证；认证照常成功，只丢这一次活动时间。
/// 写入变慢时每个请求都会走到这里，日志按进程每 10 秒至多一条，`suppressed` 是其间省略的次数。
#[cfg(feature = "storage-sql")]
pub(crate) fn failed(detail: impl std::fmt::Display) {
    use std::sync::OnceLock;
    use std::time::Instant;
    static ANCHOR: OnceLock<Instant> = OnceLock::new();
    static NEXT_LOG: AtomicU64 = AtomicU64::new(0);
    static SUPPRESSED: AtomicU64 = AtomicU64::new(0);
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    FAILURES.fetch_add(1, Ordering::Relaxed);
    // 单调时钟：墙钟回拨时按墙钟计的窗口会把续期失败日志压住回拨的时长。
    let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
    let due = || now >= NEXT_LOG.load(Ordering::Acquire);
    if due() {
        // 先取走计数再推进时刻：推进之后的失败只进入下一条日志的计数。
        let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if due() {
            let suppressed = SUPPRESSED.swap(0, Ordering::AcqRel);
            NEXT_LOG.store(now + 10, Ordering::Release);
            tracing::warn!(error = %detail, suppressed, "authentication activity renewal failed");
            return;
        }
    }
    SUPPRESSED.fetch_add(1, Ordering::AcqRel);
}
