use crate::settings::flags::Features;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文（handler、Task、durable 订阅、命令）取 [`Features`]；没有注册 `SettingsPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxFeatures {
    fn features(&self) -> Result<Arc<Features>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxFeatures for C {
    #[track_caller]
    fn features(&self) -> Result<Arc<Features>, AppErr> {
        self.as_ref().require_state::<Features>()
    }
}
