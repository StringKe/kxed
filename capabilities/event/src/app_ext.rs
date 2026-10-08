use crate::{Event, EventService, Reject};
use kxed_core::AppCtx;

/// 从任何带 `AppCtx` 的上下文发布 Event。service 取自 `AppState`，没有安装 `EventPlugin` 时返回 `Reject::Closed`；
/// 启动屏障之前与 drain 之后由 service 自身的准入闸门返回 `Reject::Closed`。
pub trait AppCtxEvents {
    /// 本机有订阅者却全部拒收（队列满）、也没有对端接纳时返回 `Busy`，N=1 与 N>1 同一结局，表见 SPEC 第 7.9 节。
    fn emit<E: Event>(&self, event: E) -> Result<(), Reject>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxEvents for C {
    fn emit<E: Event>(&self, event: E) -> Result<(), Reject> {
        self.as_ref()
            .state::<EventService>()
            .ok_or(Reject::Closed)?
            .emit(event)
    }
}
