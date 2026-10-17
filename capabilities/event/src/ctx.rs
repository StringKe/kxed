use crate::{Event, EventService, Reject};
use kxed_core::AppCtx;

/// capability 层的同步扇出，只投递缺省与 `every_process` 订阅者，供不经 facade 的 host 使用。
/// 应用经 `kxed::prelude` 拿到的是 facade 的 `ctx.emit(event).await`，它同时投递 durable 订阅者。
/// service 取自 `AppState`，没有安装 `EventPlugin` 或在启动屏障之前、drain 之后返回 `Reject::Closed`。
pub trait AppCtxEventFanout {
    /// 本机有订阅者却全部拒收（队列满）、也没有对端接纳时返回 `Busy`，N=1 与 N>1 同一结局，表见 SPEC 第 7.9 节。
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
