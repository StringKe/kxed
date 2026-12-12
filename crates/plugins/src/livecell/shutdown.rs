//! Livecell 的 shutdown 窗口是按 `ctx.slice` 取的子预算，drain 等在途命令时先为它和其后的 plugin 留出预留：
//! 卡住的命令与卡住的 `drop_component` 都只影响 Livecell 自己，排在后面的 plugin（如关连接池的 SeaORM）仍有预算。

use kxed_core::plugin::PluginStop;
use kxed_livecell::{LivecellRuntime, RuntimeError};
use std::time::Duration;

const WINDOW_FRACTION: f32 = 0.25;
const WINDOW_FLOOR: Duration = Duration::from_millis(500);
/// drain 等在途命令时留出的预算：一半给自己的 shutdown 窗口，一半给其后的 plugin。
pub(crate) const DRAIN_RESERVE_FRACTION: f32 = 2.0 * WINDOW_FRACTION;
pub(crate) const DRAIN_RESERVE_FLOOR: Duration = Duration::from_secs(1);

pub(crate) async fn run(runtime: &LivecellRuntime, ctx: PluginStop) -> Result<(), RuntimeError> {
    let window = tokio::time::sleep(ctx.slice(WINDOW_FRACTION, WINDOW_FLOOR));
    runtime.shutdown_until(window).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::livecell::LivecellPlugin;
    use kxed_core::plugin::{Plugin, PluginResult};
    use kxed_core::testing::PluginHarness;
    use kxed_livecell::{
        ClientKind, ClientMessage, ComponentCall, ComponentEvent, EventCtx, LiveComponent,
        LiveResult, LivecellLimits, MountedPage, RenderCtx, RenderSink, Viewer, PROTOCOL_VERSION,
    };
    use std::sync::{Arc, Mutex};
    use tokio::time::Instant;

    const TOTAL: Duration = Duration::from_secs(2);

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

    /// 先于 Livecell 注册，shutdown 因此排在 Livecell 之后；记下自己的 shutdown 开始时刻。
    #[derive(Clone, Default)]
    struct Downstream(Arc<Mutex<Option<Instant>>>);

    impl Plugin for Downstream {
        async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
            let started = Instant::now();
            tokio::time::sleep(Duration::from_millis(10)).await;
            *self.0.lock().unwrap() = Some(started);
            Ok(())
        }
    }

    /// 返回从开始停机到下游 plugin 开始 shutdown 的时长，即 Livecell 用掉的预算。
    async fn shutdown_with_a_stuck_page(limits: LivecellLimits) -> (Duration, LivecellRuntime) {
        let livecell = LivecellPlugin::with_limits(limits)
            .unwrap()
            .page("/stuck", || StuckDrop)
            .unwrap();
        let runtime = livecell.runtime();
        let downstream = Downstream::default();
        let mut running = PluginHarness::new()
            .shutdown_timeout(TOTAL)
            .plugin(downstream.clone())
            .plugin(livecell)
            .boot()
            .await
            .unwrap();
        runtime
            .mount("/stuck", None, Viewer::anonymous())
            .await
            .unwrap();

        let began = Instant::now();
        running
            .shutdown()
            .await
            .expect("the downstream shutdown still has budget");
        let started = *downstream.0.lock().unwrap();
        let started = started.expect("the downstream shutdown ran to completion");
        (started - began, runtime)
    }

    #[tokio::test(start_paused = true)]
    async fn a_hung_drop_times_out_inside_the_window_and_leaves_budget_downstream() {
        let drop_timeout = Duration::from_millis(100);
        let (spent, runtime) = shutdown_with_a_stuck_page(LivecellLimits {
            drop_timeout,
            ..LivecellLimits::default()
        })
        .await;

        assert!(spent >= drop_timeout && spent < WINDOW_FLOOR, "{spent:?}");
        assert_eq!(runtime.metrics_snapshot().drop_timeout_total, 1);
        let rendered = crate::livecell::metrics::runtime_metrics(Some(&runtime));
        assert!(
            rendered.contains("\nkxed_livecell_drop_timeout_total 1\n"),
            "{rendered}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_window_caps_shutdown_when_drop_timeout_is_longer() {
        let (spent, runtime) = shutdown_with_a_stuck_page(LivecellLimits::default()).await;

        assert!(spent >= WINDOW_FLOOR && spent < TOTAL, "{spent:?}");
        assert_eq!(runtime.metrics_snapshot().drop_timeout_total, 0);
    }

    #[derive(Clone, Default)]
    struct StuckEvent(Arc<tokio::sync::Notify>);

    impl LiveComponent for StuckEvent {
        async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
            self.0.notify_one();
            std::future::pending().await
        }

        fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_escaped("stuck");
        }
    }

    fn event(mounted: &MountedPage) -> ClientMessage {
        ClientMessage {
            version: PROTOCOL_VERSION,
            connection: mounted.connection.clone(),
            page: mounted.page.clone(),
            guard: None,
            csrf: mounted.csrf.clone(),
            revision: mounted.revision,
            event_id: "stuck".to_string(),
            kind: ClientKind::Event,
            target: "go".to_string(),
            payload: serde_json::json!({}),
            updates: Vec::new(),
            calls: vec![ComponentCall {
                method: "go".to_string(),
                params: Vec::new(),
                metadata: serde_json::json!({}),
            }],
            last_applied_seq: None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_stuck_command_leaves_shutdown_budget_for_the_plugins_after_livecell() {
        let entered = StuckEvent::default();
        let factory = entered.clone();
        let livecell = LivecellPlugin::with_limits(LivecellLimits::default())
            .unwrap()
            .page("/stuck", move || factory.clone())
            .unwrap();
        let runtime = livecell.runtime();
        let downstream = Downstream::default();
        let mut running = PluginHarness::new()
            .shutdown_timeout(TOTAL)
            .plugin(downstream.clone())
            .plugin(livecell)
            .boot()
            .await
            .unwrap();
        let slot = running
            .require_state::<crate::livecell::socket::ForwardSlot>()
            .unwrap();
        let commands = slot.commands().clone();
        let mounted = runtime
            .mount("/stuck", None, Viewer::anonymous())
            .await
            .unwrap();
        let command = tokio::spawn(async move {
            let viewer = Viewer::anonymous();
            let event = runtime.check_command(event(&mounted)).unwrap();
            crate::livecell::handle_detached(&runtime, &commands, event, &viewer).await
        });
        entered.0.notified().await;

        let began = Instant::now();
        let _ = running.shutdown().await;
        let started = *downstream.0.lock().unwrap();
        let started = started.expect("the downstream shutdown ran to completion");
        let spent = started - began;
        assert!(spent > TOTAL / 4 && spent < TOTAL, "{spent:?}");
        assert_eq!(command.await.unwrap(), Err(RuntimeError::Interrupted));
    }
}
