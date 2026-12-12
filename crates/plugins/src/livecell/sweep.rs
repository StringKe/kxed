//! 周期回收过期 page：睡眠与释放两段都可被 stop 打断，防止卡住的 `drop_component` 让 shutdown 等到 task group 截断时刻；被打断的释放回到 engine 队列由 shutdown 收尾。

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
        ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellLimits, RenderCtx, RenderSink,
        Viewer,
    };

    struct StuckDrop;

    impl LiveComponent for StuckDrop {
        async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_escaped("stuck");
        }

        async fn drop_component(&mut self) -> LiveResult {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn a_stuck_release_does_not_keep_the_sweep_from_stopping() {
        let runtime = Arc::new(
            LivecellRuntime::with_limits(LivecellLimits {
                resume_idle_timeout: Duration::from_millis(1),
                unconnected_idle_timeout: Duration::from_millis(1),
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
        // 摘除与取走待释放组件在 sweep 的同一次 poll 里完成：两者都归零时释放已停在卡住的 drop 上。
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            loop {
                let snapshot = runtime.metrics_snapshot();
                if snapshot.pages == 0 && snapshot.retiring_components == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the sweep took the expired page into its release");
        assert!(
            !sweep.is_finished(),
            "the release is parked on the stuck drop"
        );

        signal.cancel();
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, sweep)
            .await
            .expect("the sweep observes stop while a drop is in flight")
            .expect("sweep task");
        assert_eq!(runtime.metrics_snapshot().retiring_components, 1);
    }
}
