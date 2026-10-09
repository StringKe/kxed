use super::TaskStoreError;
use std::fmt::Display;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// 后端故障期间每次轮询都会失败，逐条 warn 会刷屏；每个间隔只写一条 warn，其余计入下一条的 `suppressed`。
const WARN_INTERVAL: Duration = Duration::from_secs(30);

static EPOCH: OnceLock<Instant> = OnceLock::new();
static NEXT_WARN_MILLIS: AtomicU64 = AtomicU64::new(0);
static SUPPRESSED: AtomicU64 = AtomicU64::new(0);

/// 驱动错误在这里折叠为可重试的 `Unavailable`，认证、DNS、库不存在、只读副本或 OOM 只能从日志里的错误分类分辨。
pub(super) fn unavailable(error: impl Display + 'static) -> TaskStoreError {
    log(error, false);
    TaskStoreError::Unavailable
}

/// 写入语句失败但调用方只拿到 `CommitUnknown` 或批次回滚后的 `Unavailable`，驱动错误只能从这条日志里找到。与 [`unavailable`] 共用限频。
#[cfg(feature = "storage-sql")]
pub(super) fn commit_unknown(error: impl Display + 'static) {
    log(error, true);
}

/// `DbErr` 原文可能带连接串与 SQL，只记 `ErrorCause` 的 kind 与 code；其他后端错误照记原文。
fn log(error: impl Display + 'static, write_unknown: bool) {
    #[cfg(feature = "storage-sql")]
    if let Some(error) = (&error as &dyn std::any::Any).downcast_ref::<sea_orm::DbErr>() {
        super::sql::observe_read_only(error);
        let cause = kxed_core::database::ErrorCause::of(error);
        return throttled(write_unknown, Some(cause.kind), cause.code.as_deref(), None);
    }
    throttled(write_unknown, None, None, Some(&error));
}

fn throttled(
    write_unknown: bool,
    kind: Option<&str>,
    code: Option<&str>,
    error: Option<&dyn Display>,
) {
    let error = error.map(tracing::field::display);
    let now = millis(EPOCH.get_or_init(Instant::now).elapsed());
    let due = || now >= NEXT_WARN_MILLIS.load(Ordering::Acquire);
    if due() {
        // 先取走计数再推进时刻：推进之后的失败只进入下一条日志的计数。
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if due() {
            let suppressed = SUPPRESSED.swap(0, Ordering::AcqRel);
            NEXT_WARN_MILLIS.store(now.saturating_add(millis(WARN_INTERVAL)), Ordering::Release);
            if write_unknown {
                tracing::warn!(
                    kind,
                    code,
                    error,
                    suppressed,
                    "Task storage backend call failed; the write was not confirmed"
                );
            } else {
                tracing::warn!(
                    kind,
                    code,
                    error,
                    suppressed,
                    "Task storage backend call failed; treated as transient Unavailable"
                );
            }
            return;
        }
    }
    SUPPRESSED.fetch_add(1, Ordering::AcqRel);
    tracing::debug!(kind, code, error, "Task storage backend call failed");
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
