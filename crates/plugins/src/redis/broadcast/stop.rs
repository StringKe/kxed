//! 组合停机信号（订阅关闭、总线 `PluginStopToken`、外部取消通道）与指数退避计算。

use kxed_core::plugin::PluginStopToken;
use std::time::Duration;
use tokio::sync::watch;

/// 统一聚合多路取消信号；任一信号触发即视为已取消。
#[derive(Clone)]
pub(super) struct StopMonitor {
    local_close: watch::Receiver<bool>,
    bus_stop: Option<PluginStopToken>,
    opt_stop: Option<PluginStopToken>,
    opt_cancel: Option<watch::Receiver<bool>>,
}

impl StopMonitor {
    pub(super) fn new(
        local_close: watch::Receiver<bool>,
        bus_stop: Option<PluginStopToken>,
        opt_stop: Option<PluginStopToken>,
        opt_cancel: Option<watch::Receiver<bool>>,
    ) -> Self {
        Self {
            local_close,
            bus_stop,
            opt_stop,
            opt_cancel,
        }
    }

    pub(super) fn is_cancelled(&self) -> bool {
        *self.local_close.borrow()
            || self
                .bus_stop
                .as_ref()
                .is_some_and(PluginStopToken::is_cancelled)
            || self
                .opt_stop
                .as_ref()
                .is_some_and(PluginStopToken::is_cancelled)
            || self.opt_cancel.as_ref().is_some_and(|rx| *rx.borrow())
    }

    pub(super) async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let mut local = self.local_close.clone();
        let bus = self.bus_stop.clone();
        let opt = self.opt_stop.clone();
        let cancel = self.opt_cancel.clone();
        tokio::select! {
            biased;
            () = wait_watch_true(&mut local) => {}
            () = wait_plugin_stop(bus) => {}
            () = wait_plugin_stop(opt) => {}
            () = wait_optional_watch(cancel) => {}
        }
    }
}

async fn wait_watch_true(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|stopped| *stopped).await;
}

async fn wait_plugin_stop(token: Option<PluginStopToken>) {
    match token {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

async fn wait_optional_watch(rx: Option<watch::Receiver<bool>>) {
    match rx {
        Some(mut rx) => wait_watch_true(&mut rx).await,
        None => std::future::pending().await,
    }
}

/// 按 `initial * 2^(attempt - 1)` 计算指数退避间隔并封顶到 `max`。
pub(super) fn backoff_delay(initial: Duration, max: Duration, attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(20);
    let factor = 1_u32 << shift;
    initial.saturating_mul(factor).min(max)
}
