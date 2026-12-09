//! 按 key 限频的日志闸门：复用 `kxed_utils::log_gate::KeyedLogWindow`。

use kxed_utils::log_gate::KeyedLogWindow;
use tokio::time::Instant;

/// owner 侧日志的事件类别；与命名空间一起组成限频 key，一类故障刷屏不会压掉另一类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum OwnerLog {
    ActivateFailed,
    CallPanic,
    NotifyPanic,
    CallTimeout,
    NotifyTimeout,
    CallEncode,
    NotifyEncode,
    NotifyBusiness,
    TickError,
    TickPanic,
    DeactivatePanic,
    DeactivateForced,
}

/// key 的个数由编译期声明的 Resident 类型数与 [`OwnerLog`] 的变体数限定。
#[derive(Default)]
pub(crate) struct LogGate {
    inner: KeyedLogWindow<(&'static str, OwnerLog)>,
}

impl LogGate {
    /// 放行时返回自上次放行以来被压下的条数；`None` 表示本条应被压下。
    pub(crate) fn admit(&self, name: &'static str, event: OwnerLog, now: Instant) -> Option<u64> {
        self.inner.admit((name, event), now.into_std())
    }
}
