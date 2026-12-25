#[cfg(not(kxed_loom))]
use super::announce::Announce;
use crate::session::metrics::SessionBackendOperation;
use std::cell::{Cell, RefCell};
#[cfg(not(kxed_loom))]
use std::sync::OnceLock;
#[cfg(not(kxed_loom))]
use std::time::Instant;
use tower_sessions_core::session::Id;
use tower_sessions_core::session_store::Error;

tokio::task_local! {
    /// 当前请求内是否发生过存储后端故障，用于将响应写回阶段的 500 统一转换为 503。
    pub(crate) static FAILED: Cell<bool>;
    /// 当前请求内读取失败过的会话 ID，避免多个提取器对同一故障会话重复等待超时。
    pub(crate) static FAILED_LOADS: RefCell<Vec<Id>>;
}

pub(crate) fn load_failed_before(id: &Id) -> bool {
    FAILED_LOADS
        .try_with(|failed| failed.borrow().contains(id))
        .unwrap_or(false)
}

pub(crate) fn note_load_failure(id: &Id) {
    let _ = FAILED_LOADS.try_with(|failed| failed.borrow_mut().push(*id));
}

#[cfg(not(kxed_loom))]
const LOG_EVERY_SECS: u64 = 10;
#[cfg(not(kxed_loom))]
static ANCHOR: OnceLock<Instant> = OnceLock::new();
#[cfg(not(kxed_loom))]
static ANNOUNCE: Announce = Announce::new();

/// 记录后端故障并按单调时钟每 10 秒限频告警，日志仅输出操作与错误类别以防泄露连接串。
pub(crate) fn note(operation: SessionBackendOperation, kind: &'static str) {
    let _ = FAILED.try_with(|failed| failed.set(true));
    #[cfg(not(kxed_loom))]
    {
        let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
        if let Some(suppressed) = ANNOUNCE.enter(now, LOG_EVERY_SECS) {
            tracing::warn!(
                operation = operation.as_str(),
                kind,
                suppressed,
                "session backend call failed"
            );
        }
    }
    #[cfg(kxed_loom)]
    let _ = (operation, kind);
}

pub(crate) fn kind(error: &Error) -> &'static str {
    match error {
        Error::Encode(_) => "encode",
        Error::Decode(_) => "decode",
        Error::Backend(_) => "backend",
    }
}
