use crate::settings::events::SettingsEventBus;
use crate::settings::groups::handle::Groups;
use crate::settings::groups::{SettingsError, SettingsGroup};
use kxed_core::{AppCtx, AppErr};
use std::future::Future;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文（handler、Task、durable 订阅、命令）读写设置组；没有注册 `SettingsPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxSettings {
    /// 整组取值与它的版本。没有写过的组返回 `T::default()` 与版本 0。
    fn settings<T: SettingsGroup>(&self) -> impl Future<Output = Result<(T, i64), AppErr>> + Send;

    /// 以读到的版本为条件保存整组，返回新版本；期间别处已经保存过时是 409 `settings_version_conflict`，存储不变。
    fn save_settings<T: SettingsGroup>(
        &self,
        value: &T,
        version: i64,
    ) -> impl Future<Output = Result<i64, AppErr>> + Send;

    /// 返回进程内设置与特性开关变更广播总线句柄。
    fn settings_events(&self) -> Result<Arc<SettingsEventBus>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxSettings for C {
    #[track_caller]
    fn settings<T: SettingsGroup>(&self) -> impl Future<Output = Result<(T, i64), AppErr>> + Send {
        let groups = self.as_ref().require_state::<Groups>();
        async move { Ok(groups?.read::<T>().await?) }
    }

    #[track_caller]
    fn save_settings<T: SettingsGroup>(
        &self,
        value: &T,
        version: i64,
    ) -> impl Future<Output = Result<i64, AppErr>> + Send {
        let groups = self.as_ref().require_state::<Groups>();
        let encoded = serde_json::to_value(value)
            .map_err(|_| SettingsError::Storage("settings encoding failed".to_owned()));
        async move { Ok(groups?.save::<T>(encoded?, version).await?) }
    }

    #[track_caller]
    fn settings_events(&self) -> Result<Arc<SettingsEventBus>, AppErr> {
        self.as_ref().require_state::<SettingsEventBus>()
    }
}
