use crate::fabric::metrics::{InboundDrop, Metrics};
use crate::fabric::types::{EnvelopeParts, MailboxHandler, NodeId};
use futures_util::FutureExt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// 本机与远端 Tell 共用同一 panic 边界：只丢弃这一帧并计入 inbound drop，本机 worker 与远端 session 都继续服务，与 Ask handler panic 的处理一致。
pub(crate) fn route_tell_contained(
    handler: &dyn MailboxHandler,
    parts: EnvelopeParts,
    metrics: &Metrics,
    peer: Option<NodeId>,
) {
    let kind = parts.kind;
    let routed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        handler.route_tell_parts(parts)
    }));
    let dropped = match routed {
        Ok(Ok(())) => return,
        Ok(Err(reason)) => {
            // Busy 与 NoRoute 是容量与路由的常态结果，只计数；其余拒绝按 kind 限频，洪泛不会逐帧写日志。
            let dropped = InboundDrop::from_reject(reason);
            if dropped == InboundDrop::Rejected && metrics.warn_permit(kind) {
                tracing::warn!(
                    ?peer,
                    wire_kind = kind,
                    ?reason,
                    "fabric Tell route rejected"
                );
            }
            dropped
        }
        Err(_) => {
            if metrics.warn_permit(kind) {
                tracing::error!(?peer, wire_kind = kind, "fabric Tell route panicked");
            }
            InboundDrop::Panic
        }
    };
    metrics.record_inbound_drop(dropped);
}

/// 调用方放弃、停机时 Ask handler future 在 await 点被丢弃，析构的是 handler 自己的状态：
/// 析构 panic 与 handler panic 一样只记日志，不算执行任务失败，也不关闭 session。
pub(crate) struct AbandonableAsk<F> {
    future: Option<F>,
    kind: u16,
}

impl<F: Future + Unpin> AbandonableAsk<F> {
    pub(crate) fn new(kind: u16, future: F) -> Self {
        Self {
            future: Some(future),
            kind,
        }
    }
}

impl<F: Future + Unpin> Future for AbandonableAsk<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<F::Output> {
        self.future
            .as_mut()
            .expect("ask handler polled after completion")
            .poll_unpin(context)
    }
}

impl<F> Drop for AbandonableAsk<F> {
    fn drop(&mut self) {
        let Some(future) = self.future.take() else {
            return;
        };
        let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            kxed_core::within_handler(|| drop(future))
        }));
        if dropped.is_err() {
            tracing::error!(
                wire_kind = self.kind,
                "fabric ask handler panicked while its future was dropped"
            );
        }
    }
}

#[derive(Default)]
pub(crate) struct AskExecutor {
    tasks: TaskTracker,
    stop: CancellationToken,
}

impl AskExecutor {
    // 调用方先持有 handler permit，执行任务数才与现有准入容量相同。
    pub(crate) fn spawn(
        &self,
        future: impl Future<Output = ()> + Send + 'static,
        on_panic: impl FnOnce() + Send + 'static,
    ) {
        let stop = self.stop.clone();
        self.tasks.spawn(async move {
            tokio::select! {
                biased;
                () = stop.cancelled() => {}
                result = std::panic::AssertUnwindSafe(future).catch_unwind() => {
                    if result.is_err() {
                        on_panic();
                    }
                }
            }
        });
    }

    pub(crate) fn close(&self) {
        self.stop.cancel();
        self.tasks.close();
    }

    // 必须先停止接纳任务的 consumer，避免 wait 返回后又注册任务。
    pub(crate) async fn wait(&self) {
        self.tasks.wait().await;
    }
}

impl Drop for AskExecutor {
    fn drop(&mut self) {
        self.close();
    }
}
