use super::EventDelivery;
use crate::handler::invoke_event_on;
use crate::metrics::EventMetrics;
use crate::EventOn;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{AppCtx, TraceContext};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{mpsc, watch};
use tracing::Instrument as _;

pub(crate) struct SubscriberRunner {
    pub(super) handler: &'static EventOn,
    pub(super) receiver: mpsc::Receiver<EventDelivery>,
    pub(super) metrics: Arc<EventMetrics>,
    pub(super) app: AppCtx,
}

impl SubscriberRunner {
    /// handler 没有取消信号：drain 给出的放弃时刻一到就 drop 在途调用，否则 managed task 的收尾会等满全局期限，Presence 的最终快照拿不到预算。
    pub(crate) async fn run(
        mut self,
        mut abandon: watch::Receiver<Option<Instant>>,
    ) -> PluginResult {
        while let Some(delivery) = self.receiver.recv().await {
            if abandon_elapsed(&abandon) {
                drop(delivery);
                return Err(self.abandon_queue(1, "started no further"));
            }
            let parts = delivery.into_parts();
            let span = handle_span(self.handler, parts.publisher.trace.as_ref());
            let timer = self.metrics.start_handler(self.handler.identity);
            let invocation = invoke_event_on(
                self.handler,
                (parts.payload, parts.publisher.origin),
                self.app.clone(),
                &self.metrics,
            );
            let cancelled = tokio::select! {
                biased;
                () = invocation.instrument(span) => false,
                () = abandoned(&mut abandon) => true,
            };
            drop((timer, parts.leases));
            if cancelled {
                return Err(self.abandon_queue(0, "cancelled an in-flight"));
            }
        }
        Ok(())
    }

    /// 先 close 再清空：close 之后到达的投递在 `try_send` 处按 Closed 计数，
    /// 这里只计 close 之前已经排队的那部分，两边不重不漏。
    fn abandon_queue(&mut self, taken: u64, action: &str) -> PluginError {
        self.receiver.close();
        let mut dropped = taken;
        while self.receiver.try_recv().is_ok() {
            dropped += 1;
        }
        self.metrics
            .record_abandoned(self.handler.identity, dropped);
        PluginError::message(format!(
            "event handler drain slice elapsed; {action} {} handler and dropped {dropped} queued events",
            self.handler.identity
        ))
    }
}

/// 有 emit 方的 trace 上下文时以它为父节点（跨进程帧来自 envelope），未安装导出时退回本地 span。
fn handle_span(handler: &EventOn, trace: Option<&TraceContext>) -> tracing::Span {
    trace
        .and_then(|parent| kxed_core::trace::instrument(parent, "event.handle"))
        .unwrap_or_else(|| tracing::info_span!("event.handle", event_identity = handler.identity))
}

fn abandon_elapsed(abandon: &watch::Receiver<Option<Instant>>) -> bool {
    abandon
        .borrow()
        .is_some_and(|at| tokio::time::Instant::from_std(at) <= tokio::time::Instant::now())
}

async fn abandoned(abandon: &mut watch::Receiver<Option<Instant>>) {
    match abandon.wait_for(Option::is_some).await.map(|at| *at) {
        Ok(Some(at)) => tokio::time::sleep_until(at.into()).await,
        _ => std::future::pending().await,
    }
}
