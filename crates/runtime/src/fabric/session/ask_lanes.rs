use crate::fabric::types::{is_task_transport_kind, KIND_RESIDENT_CALL, KIND_TASK_EXECUTE};
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

/// 每 session 的 ask handler 并发上限。31 个远端 peer × 24 = 744 < ASK_SLOTS，余下的额度留给本机 `Dest::Local` ask 与突发。
pub(crate) const SESSION_ASK_HANDLERS: usize = 24;
/// 单一类别在这 24 个额度里最多占用的个数：一类 handler 全部挂起时，其余类别仍有 8 个额度。
pub(crate) const SESSION_ASK_CLASS_HANDLERS: usize = 16;
pub(crate) const SESSION_CONTROL_ASK_HANDLERS: usize = 4;

/// Task 执行、Resident call、Task 控制面（含 result long poll）与其余业务 ask 各自排队。
const CLASSES: usize = 4;

fn class_of(kind: u16) -> usize {
    match kind {
        KIND_TASK_EXECUTE => 0,
        KIND_RESIDENT_CALL => 1,
        kind if is_task_transport_kind(kind) => 2,
        _ => 3,
    }
}

/// 入站 ask 的执行额度：先在本类别内按到达顺序取类别额度，再取 session 共用额度。
/// 慢类别的后到 ask 只排在类别额度上，不挡其他类别进入共用额度。
pub(super) struct AskLanes {
    shared: Arc<Semaphore>,
    classes: [Arc<Semaphore>; CLASSES],
    control: Arc<Semaphore>,
}

pub(super) struct LanePermit {
    _class: OwnedSemaphorePermit,
    _shared: OwnedSemaphorePermit,
}

impl AskLanes {
    pub(super) fn new() -> Self {
        Self {
            shared: Arc::new(Semaphore::new(SESSION_ASK_HANDLERS)),
            classes: std::array::from_fn(|_| Arc::new(Semaphore::new(SESSION_ASK_CLASS_HANDLERS))),
            control: Arc::new(Semaphore::new(SESSION_CONTROL_ASK_HANDLERS)),
        }
    }

    fn class(&self, kind: u16) -> &Arc<Semaphore> {
        &self.classes[class_of(kind)]
    }

    pub(super) fn try_acquire(&self, kind: u16) -> Result<LanePermit, TryAcquireError> {
        let class = self.class(kind).clone().try_acquire_owned()?;
        let shared = self.shared.clone().try_acquire_owned()?;
        Ok(LanePermit {
            _class: class,
            _shared: shared,
        })
    }

    pub(super) async fn acquire(&self, kind: u16) -> Option<LanePermit> {
        let class = self.class(kind).clone().acquire_owned().await.ok()?;
        let shared = self.shared.clone().acquire_owned().await.ok()?;
        Some(LanePermit {
            _class: class,
            _shared: shared,
        })
    }

    pub(super) fn try_acquire_control(&self) -> Result<OwnedSemaphorePermit, TryAcquireError> {
        self.control.clone().try_acquire_owned()
    }

    pub(super) fn close(&self) {
        self.shared.close();
        for class in &self.classes {
            class.close();
        }
        self.control.close();
    }

    pub(super) fn is_closed(&self) -> bool {
        self.shared.is_closed()
    }
}

#[cfg(test)]
impl super::PeerSession {
    /// 业务 ask 共用额度的剩余数：已开始执行的 ask 先持有它才会调用 handler。
    pub(crate) fn idle_ask_handlers(&self) -> usize {
        self.ask_lanes.shared.available_permits()
    }
}
