use crate::context::HttpRequestGuard;
use crate::runtime::Runtime;
use axum::body::{Body, HttpBody};
use axum::http::StatusCode;
use axum::response::Response;
use bytes::Bytes;
use futures_util::FutureExt;
use kxed_core::{AfterResponse, AfterWork};
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

/// 准入时为业务请求放进请求扩展的 `ctx.after_response` 队列，响应产生时由准入层取走。
pub(super) struct AfterResponseSlot {
    queue: AfterResponse,
    runtime: Arc<Runtime>,
}

impl AfterResponseSlot {
    pub(super) fn install(request: &mut axum::extract::Request, runtime: &Arc<Runtime>) -> Self {
        let queue = AfterResponse::new();
        request.extensions_mut().insert(queue.clone());
        Self {
            queue,
            runtime: runtime.clone(),
        }
    }

    /// 关闭登记；没有响应（panic）或响应是 5xx 时在 handler 作用域内丢弃已登记的任务，不执行。
    pub(super) fn settle(
        self,
        status: Option<StatusCode>,
        guard: &HttpRequestGuard,
    ) -> Option<Deferred> {
        let work = self.queue.take();
        if work.is_empty() {
            return None;
        }
        if status.is_none_or(|status| status.is_server_error()) {
            guard.drop_in_handler_scope(work, "after_response");
            return None;
        }
        Some(Deferred {
            work,
            runtime: self.runtime,
            request_id: guard.request_id().into(),
        })
    }
}

/// 已登记、等响应写完再执行的任务。
pub(super) struct Deferred {
    work: Vec<AfterWork>,
    runtime: Arc<Runtime>,
    request_id: Arc<str>,
}

impl Deferred {
    /// 响应 body 析构（写完或连接断开）之后再开始执行。
    pub(super) fn after_body(self, response: Response) -> Response {
        response.map(|inner| {
            Body::new(DeferredBody {
                inner,
                deferred: Some(self),
            })
        })
    }

    /// 计入 HTTP 连接的 tracker：drain 在 graceful 窗口内等它结束，窗口到期与连接一起取消。
    fn spawn(self) {
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let cancel = self.runtime.http_connection_cancel.clone();
        if cancel.is_cancelled() {
            return;
        }
        let tracker = self.runtime.http_connections.clone();
        tracker.spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => {}
                () = self.run() => {}
            }
        });
    }

    /// 每个任务的期限从它开始执行时起算，预算与 handler 相同。
    async fn run(self) {
        let budget = self.runtime.limits.http_timeouts.handler;
        for work in self.work {
            let deadline = std::time::Instant::now().checked_add(budget);
            let work = kxed_core::within_handler_future("http", async move {
                work(deadline).await;
            });
            if AssertUnwindSafe(work).catch_unwind().await.is_err() {
                self.runtime
                    .handler_panicked("http", "after_response", Some(&self.request_id));
            }
        }
    }
}

struct DeferredBody {
    inner: Body,
    deferred: Option<Deferred>,
}

impl HttpBody for DeferredBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.get_mut().inner).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

/// 先析构内层 body 交还请求名额，再开始执行。
impl Drop for DeferredBody {
    fn drop(&mut self) {
        drop(std::mem::take(&mut self.inner));
        if let Some(deferred) = self.deferred.take() {
            deferred.spawn();
        }
    }
}
