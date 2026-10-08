//! 页面组件与 Resource service 在 `App::run` 之前构造，那时还没有 `AppCtx`。它们在构造期持有
//! 这个句柄，`LivecellPlugin` 的 start 再填入本进程的 `AppCtx`，页面动作由此调用 Task、Event、
//! Resident 与 push。runtime 层不认识 kxed-core，桥因此放在 host adapter。

use crate::{LiveError, LiveResult};
use kxed_core::AppCtx;
use std::sync::{Arc, OnceLock};

/// 页面动作取得 `AppCtx` 的句柄，克隆共享同一个槽位。由 [`crate::LivecellPlugin::app_ctx`] 发放。
#[derive(Clone, Default)]
pub struct LivecellAppCtx(Arc<OnceLock<AppCtx>>);

impl LivecellAppCtx {
    /// `LivecellPlugin` start 之前（包括脱离 App 直接驱动 runtime 的测试）为 None。
    pub fn get(&self) -> Option<AppCtx> {
        self.0.get().cloned()
    }

    /// 未启动时按服务暂不可用回给页面：原因只进日志，浏览器看到固定文案。
    pub fn require(&self) -> LiveResult<AppCtx> {
        self.get()
            .ok_or_else(|| LiveError::unavailable("AppCtx is installed when LivecellPlugin starts"))
    }

    pub(crate) fn install(&self, app: AppCtx) {
        let _ = self.0.set(app);
    }
}

impl std::fmt::Debug for LivecellAppCtx {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LivecellAppCtx")
            .field("installed", &self.0.get().is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::{LiveErrorKind, LivecellPlugin, LivecellRuntime};
    use kxed_core::testing::PluginHarness;

    #[tokio::test]
    async fn the_handle_is_filled_by_start_and_shares_the_process_state() {
        let plugin = LivecellPlugin::new();
        let handle = plugin.app_ctx();
        let early = handle.clone();
        assert!(handle.get().is_none());
        assert_eq!(
            handle.require().unwrap_err().kind(),
            LiveErrorKind::Unavailable
        );

        let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
        let app = early.require().unwrap();
        let installed = app.require_state::<LivecellRuntime>().unwrap();
        let provided = running.require_state::<LivecellRuntime>().unwrap();
        assert!(std::sync::Arc::ptr_eq(&installed, &provided));
        assert!(app.request_context().is_none());
        running.shutdown().await.unwrap();
    }
}
