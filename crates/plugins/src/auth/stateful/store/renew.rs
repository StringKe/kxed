#[cfg(all(
    any(
        feature = "auth-redis",
        feature = "auth-sql",
        all(feature = "auth", feature = "seaorm")
    ),
    not(kxed_loom)
))]
use crate::auth::metrics::announce::Announce;
#[cfg(not(kxed_loom))]
use crate::sync::atomic::{AtomicU64, Ordering};
#[cfg(all(
    any(
        feature = "auth-redis",
        feature = "auth-sql",
        all(feature = "auth", feature = "seaorm")
    ),
    not(kxed_loom)
))]
use std::sync::OnceLock;
#[cfg(all(
    any(
        feature = "auth-redis",
        feature = "auth-sql",
        all(feature = "auth", feature = "seaorm")
    ),
    not(kxed_loom)
))]
use std::time::Instant;

#[cfg(not(kxed_loom))]
static FAILURES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn failures() -> u64 {
    #[cfg(not(kxed_loom))]
    {
        FAILURES.load(Ordering::Relaxed)
    }
    #[cfg(kxed_loom)]
    {
        0
    }
}

/// 记录认证已通过但活动续期写入失败或超预算的事件，按进程 10 秒时间窗限频输出告警。
#[cfg(any(
    feature = "auth-redis",
    feature = "auth-sql",
    all(feature = "auth", feature = "seaorm")
))]
pub(crate) fn failed(detail: impl std::fmt::Display) {
    #[cfg(not(kxed_loom))]
    {
        static ANCHOR: OnceLock<Instant> = OnceLock::new();
        static ANNOUNCE: Announce = Announce::new();
        FAILURES.fetch_add(1, Ordering::Relaxed);
        // 单调时钟：墙钟回拨时按墙钟计的窗口会把续期失败日志压住回拨的时长。
        let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
        if let Some(suppressed) = ANNOUNCE.enter(now, 10) {
            tracing::warn!(error = %detail, suppressed, "authentication activity renewal failed");
        }
    }
    #[cfg(kxed_loom)]
    let _ = &detail;
}
