use crate::state_machine::runtime::StateMachineHandle;
use kxed_core::{AppCtxAccess, AppErr};
use std::sync::Arc;

/// 为 `AppCtx`、`Ws` 等上下文提供快捷获取状态机运行时句柄的扩展 trait。
pub trait AppCtxStateMachine {
    /// 获取已注册的 [`StateMachineHandle`]。
    fn state_machine(&self) -> Result<Arc<StateMachineHandle>, AppErr>;
}

impl<T: AppCtxAccess + ?Sized> AppCtxStateMachine for T {
    fn state_machine(&self) -> Result<Arc<StateMachineHandle>, AppErr> {
        self.require_state::<StateMachineHandle>()
    }
}
