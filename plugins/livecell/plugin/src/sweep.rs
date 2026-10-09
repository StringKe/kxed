//! 周期回收过期 page。睡眠与释放两段都可被 stop 打断：卡住的 `drop_component` 不能让
//! shutdown 等到 task group 的截断时刻；被打断的释放回到 engine 队列，由 shutdown 收尾。

use kxed_core::plugin::PluginStopToken;
use kxed_livecell::LivecellRuntime;
use std::sync::Arc;
use std::time::Duration;

pub(crate) async fn run(runtime: Arc<LivecellRuntime>, interval: Duration, stop: PluginStopToken) {
    loop {
        tokio::select! {
            _ = stop.cancelled() => return,
            _ = tokio::time::sleep(interval) => {}
        }
        tokio::select! {
            _ = stop.cancelled() => return,
            _ = runtime.sweep_expired() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::plugin::PluginStopSignal;
    use kxed_livecell::{
        ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellLimits,
        RenderContext, Viewer,
    };

    struct StuckDrop;

    impl LiveComponent for StuckDrop {
        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
            Html::text("stuck")
        }

        fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
            Box::pin(std::future::pending())
        }
    }

    #[tokio::test]
    async fn a_stuck_release_does_not_keep_the_sweep_from_stopping() {
        let runtime = Arc::new(
            LivecellRuntime::try_new(LivecellLimits {
                resume_ttl: Duration::from_millis(1),
                unconnected_ttl: Duration::from_millis(1),
                drop_timeout: Duration::from_secs(60),
                ..LivecellLimits::default()
            })
            .expect("limits"),
        );
        runtime.page("/stuck", || StuckDrop).expect("register");
        runtime
            .mount("/stuck", None, Viewer::anonymous())
            .await
            .expect("mount");
        tokio::time::sleep(Duration::from_millis(20)).await;

        let (signal, stop) = PluginStopSignal::new();
        let sweep = tokio::spawn(run(runtime.clone(), Duration::from_millis(5), stop));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            !sweep.is_finished(),
            "the release is parked on the stuck drop"
        );

        signal.cancel();
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, sweep)
            .await
            .expect("the sweep observes stop while a drop is in flight")
            .expect("sweep task");
        assert_eq!(runtime.stats().retiring_components, 1);
    }
}
