//! 组件回调里登记、稍后在独立任务里推进的工作（`load_async` 与流）带走的面板上下文。面板默认值与查看者时区存在 task-local 里，换任务就取不到，不带走会回落到缺省值与 UTC。

use std::future::Future;

/// 登记那一刻所在面板的默认值与查看者时区；不在面板里时为空。
pub(crate) struct Carried {
    #[cfg(feature = "fly")]
    panel: Option<(
        crate::fly::panel::PanelDefaults,
        crate::fly::panel::ViewerTimezone,
    )>,
}

impl Carried {
    pub(crate) fn capture() -> Self {
        Self {
            #[cfg(feature = "fly")]
            panel: crate::fly::panel::ViewerTimezone::scoped()
                .map(|timezone| (crate::fly::panel::PanelDefaults::current(), timezone)),
        }
    }

    pub(crate) async fn run<F: Future>(self, future: F) -> F::Output {
        #[cfg(feature = "fly")]
        if let Some((defaults, timezone)) = self.panel {
            let future = crate::fly::panel::timezone::scope_async(timezone, future);
            return crate::fly::panel::defaults::scope_async(defaults, future).await;
        }
        future.await
    }
}
