use crate::event::{Event, EventService, Reject};
use kxed_core::AppCtx;

/// 面向自定义宿主的同步事件扇出扩展，向默认与 `every_process` 订阅者投递事件；未激活或停机排空期间返回 [`Reject::Closed`]。
pub trait AppCtxEventFanout {
    /// 同步扇出事件；本机订阅队列已满且无远端节点接纳时返回 [`Reject::Busy`]。
    fn emit_fanout<E: Event>(&self, event: E) -> Result<(), Reject>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxEventFanout for C {
    fn emit_fanout<E: Event>(&self, event: E) -> Result<(), Reject> {
        self.as_ref()
            .state::<EventService>()
            .ok_or(Reject::Closed)?
            .emit(event)
    }
}
