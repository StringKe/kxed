use kxed::logging::{LogDropCounter, LogGuard};
use std::sync::OnceLock;

static DROPPED: OnceLock<LogDropCounter> = OnceLock::new();

/// 返回的 guard 要活到 main 结束，drop 时刷出缓冲；`RUST_LOG` 或 `KXED_LOG_FORMAT` 非法时拒绝启动。
pub(crate) fn install() -> LogGuard {
    let guard = kxed::logging::init().unwrap_or_else(|error| panic!("logging: {error}"));
    let _ = DROPPED.set(guard.drop_counter());
    guard
}

pub(crate) fn dropped_lines() -> usize {
    DROPPED.get().map_or(0, LogDropCounter::dropped_lines)
}
