use std::sync::atomic::{AtomicU64, Ordering};

static FAILURES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn failures() -> u64 {
    FAILURES.load(Ordering::Relaxed)
}

/// 记录已确认有效、续期写入失败或超出预算的认证；认证照常成功，只丢这一次活动时间。
/// 写入变慢时每个请求都会走到这里，日志按进程每 10 秒至多一条，`suppressed` 是其间省略的次数。
#[cfg(feature = "storage-sql")]
pub(crate) fn failed(detail: impl std::fmt::Display) {
    use std::time::{SystemTime, UNIX_EPOCH};
    static LAST_LOG: AtomicU64 = AtomicU64::new(0);
    static SUPPRESSED: AtomicU64 = AtomicU64::new(0);
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    FAILURES.fetch_add(1, Ordering::Relaxed);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let due = || now >= LAST_LOG.load(Ordering::Acquire).saturating_add(10);
    if due() {
        // 先取走计数再推进时刻：推进之后的失败只进入下一条日志的计数。
        let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if due() {
            let suppressed = SUPPRESSED.swap(0, Ordering::AcqRel);
            LAST_LOG.store(now, Ordering::Release);
            tracing::warn!(%detail, suppressed, "authentication activity renewal failed");
            return;
        }
    }
    SUPPRESSED.fetch_add(1, Ordering::AcqRel);
}
