use super::TaskStoreError;
use std::fmt::Display;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// 后端故障期间每次轮询都会失败，逐条 warn 会刷屏；每个间隔只写一条带原文的 warn，其余计入下一条的 `suppressed`。
const WARN_INTERVAL: Duration = Duration::from_secs(30);

static EPOCH: OnceLock<Instant> = OnceLock::new();
static NEXT_WARN_MILLIS: AtomicU64 = AtomicU64::new(0);
static SUPPRESSED: AtomicU64 = AtomicU64::new(0);

/// 驱动错误在这里折叠为可重试的 `Unavailable`，认证、DNS、库不存在、只读副本或 OOM 只能从日志原文分辨。
pub(super) fn unavailable(error: impl Display) -> TaskStoreError {
    let now = millis(EPOCH.get_or_init(Instant::now).elapsed());
    let next = NEXT_WARN_MILLIS.load(Ordering::Acquire);
    let claimed = now >= next
        && NEXT_WARN_MILLIS
            .compare_exchange(
                next,
                now.saturating_add(millis(WARN_INTERVAL)),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok();
    if claimed {
        let suppressed = SUPPRESSED.swap(0, Ordering::AcqRel);
        tracing::warn!(%error, suppressed, "Task storage backend call failed; treated as transient Unavailable");
    } else {
        SUPPRESSED.fetch_add(1, Ordering::AcqRel);
        tracing::debug!(%error, "Task storage backend call failed");
    }
    TaskStoreError::Unavailable
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
