use super::Inner;
use crate::cache::lock::lock_ignoring_poison;
use crate::cache::CacheError;
use crate::redis::fred::prelude::{Error, ErrorKind};
use std::time::{Duration, Instant};

const WARN_INTERVAL: Duration = Duration::from_secs(10);

impl super::RedisCache {
    pub(super) fn unavailable(&self, error: impl std::fmt::Display) -> CacheError {
        self.warn(error);
        CacheError::Unavailable
    }

    /// 非幂等写失败：确定未发出时归为 `Unavailable`，其余（超时、断连、协议错误）结局未知。
    pub(super) fn unsettled(&self, error: Error) -> CacheError {
        let outcome = if never_sent(&error) {
            CacheError::Unavailable
        } else {
            CacheError::Indeterminate
        };
        self.warn(error);
        outcome
    }

    fn warn(&self, error: impl std::fmt::Display) {
        warn_throttled(&self.inner, error);
    }
}

fn warn_throttled(inner: &Inner, error: impl std::fmt::Display) {
    let mut last = lock_ignoring_poison(&inner.last_warn);
    if last.is_none_or(|at| at.elapsed() >= WARN_INTERVAL) {
        *last = Some(Instant::now());
        tracing::warn!(%error, "cache: redis command failed");
    }
}

/// Fred 在交给底层连接之前即拒绝的三类错误：命令队列满、fail-fast 未连接、router 已关闭。
pub(super) fn never_sent(error: &Error) -> bool {
    match error.kind() {
        ErrorKind::Backpressure => true,
        ErrorKind::Canceled => error.details() == "Connection closed unexpectedly.",
        ErrorKind::Unknown => matches!(
            error.details(),
            "Client is not initialized." | "Failed to send command to router."
        ),
        _ => false,
    }
}

/// 含 9 字节头的缓存值非整数串，`INCRBY` 回 `not an integer`；超出 `i64` 回 `would overflow`。
pub(super) fn not_a_counter(details: &str) -> bool {
    details.contains("not an integer") || details.contains("overflow")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_errors_raised_before_sending_count_as_not_executed() {
        let unsent = [
            Error::new(ErrorKind::Backpressure, "Max in-flight commands reached."),
            Error::new(ErrorKind::Canceled, "Connection closed unexpectedly."),
            Error::new(ErrorKind::Unknown, "Failed to send command to router."),
        ];
        assert!(unsent.iter().all(never_sent));
        let maybe_applied = [
            Error::new(ErrorKind::Timeout, "Request timed out."),
            Error::new(ErrorKind::IO, "Connection reset by peer."),
            Error::new(ErrorKind::Canceled, "Canceled."),
            Error::new(ErrorKind::Canceled, "Connection(s) closed."),
            Error::new(ErrorKind::Protocol, "Unexpected frame."),
        ];
        assert!(!maybe_applied.iter().any(never_sent));
    }
}
