use crate::{
    broadcast_with_runtime, push_with_runtime, Event, HttpRequestAdmission, Reject, RequestContext,
    Runtime, Uid,
};
use bytes::Bytes;
use std::pin::Pin;
use std::sync::Arc;

/// `AppCtx` 由 kxed-core 拥有：只依赖 kernel 的 plugin 也能取到 state、config 与 identity。
pub use kxed_core::AppCtx;

pub(crate) struct HttpRequestGuard {
    runtime: Arc<Runtime>,
    request: RequestContext,
    _admission: HttpRequestAdmission,
}

impl HttpRequestGuard {
    pub(crate) fn new(runtime: Arc<Runtime>, admission: HttpRequestAdmission) -> Self {
        let id = runtime.presence.conns.alloc();
        runtime.connections_added(1);
        let request =
            RequestContext::cancellable(http_request_id(id.0), runtime.plugin_state.clone());
        Self {
            runtime,
            request,
            _admission: admission,
        }
    }

    pub(crate) fn request_context(&self) -> RequestContext {
        self.request.clone()
    }

    pub(crate) fn is_accepting(&self) -> bool {
        self.runtime.is_accepting()
    }

    pub(crate) fn request_id(&self) -> &str {
        self.request.request_id()
    }

    pub(crate) fn handler_panicked(&self, handler: &'static str) {
        self.runtime.handler_panicked("http", handler);
    }

    pub(crate) fn record_response(&self, status: axum::http::StatusCode) {
        self.runtime.record_http_response(status);
    }

    pub(crate) fn abandoned(&self) {
        self.runtime.record_http_abandoned();
    }

    /// 在本请求的操作者作用域内同步执行，供逐次 poll 的 future 与响应体使用。
    pub(crate) fn within_request<R>(&self, run: impl FnOnce() -> R) -> R {
        kxed_core::audit::poll_within_request(&self.request, run)
    }

    /// 析构 handler 的状态同样执行用户代码：panic 计入 handler panic，不穿出 hyper 中止整条连接。
    pub(crate) fn drop_in_handler_scope<T>(&self, value: T, handler: &'static str) {
        let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.within_request(|| kxed_core::within_handler(|| drop(value)))
        }));
        if dropped.is_err() {
            self.handler_panicked(handler);
        }
    }
}

/// 与 `format!("http-{:016x}")` 同形，直接在栈上拼出再一次性分配 `Arc<str>`。
fn http_request_id(id: u64) -> Arc<str> {
    let mut text = *b"http-0000000000000000";
    const_hex::encode_to_slice(id.to_be_bytes(), &mut text[5..]).expect("16 hex digits fit a u64");
    Arc::from(std::str::from_utf8(&text).expect("hex request IDs are ASCII"))
}

impl Drop for HttpRequestGuard {
    fn drop(&mut self) {
        self.request.cancel();
        self.runtime.connections_removed(1);
    }
}

pub(crate) struct HttpRequestBody {
    inner: axum::body::Body,
    guard: HttpRequestGuard,
}

impl HttpRequestBody {
    pub(crate) fn new(inner: axum::body::Body, guard: HttpRequestGuard) -> Self {
        Self { inner, guard }
    }
}

impl axum::body::HttpBody for HttpRequestBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<std::result::Result<http_body::Frame<Self::Data>, Self::Error>>>
    {
        let this = self.get_mut();
        let guard = &this.guard;
        let inner = &mut this.inner;
        let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            guard.within_request(|| {
                kxed_core::within_handler(|| Pin::new(inner).poll_frame(context))
            })
        }));
        polled.unwrap_or_else(|_| {
            // 响应头已经发出，只能以错误结束 body 让 hyper 断开连接。
            guard.handler_panicked("response_body");
            std::task::Poll::Ready(Some(Err(axum::Error::new("HTTP response body panicked"))))
        })
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for HttpRequestBody {
    fn drop(&mut self) {
        let inner = std::mem::take(&mut self.inner);
        self.guard.drop_in_handler_scope(inner, "response_body");
    }
}

/// `Event` 属于 capability crate，进不了 kernel 的 `AppCtx`：facade 用扩展 trait 补回
/// 面向 uid 与 topic 的类型化投递。
pub trait AppCtxExt {
    fn push<E: Event>(&self, uid: Uid, event: E) -> std::result::Result<(), Reject>;

    fn broadcast<E: Event>(&self, topic: &str, event: E) -> std::result::Result<(), Reject>;
}

impl AppCtxExt for AppCtx {
    fn push<E: Event>(&self, uid: Uid, event: E) -> std::result::Result<(), Reject> {
        push_with_runtime(&operational_runtime(self)?, &uid, &event)
    }

    fn broadcast<E: Event>(&self, topic: &str, event: E) -> std::result::Result<(), Reject> {
        broadcast_with_runtime(&operational_runtime(self)?, topic, &event)
    }
}

/// `AppState` 在停机后仍然可达，所以投递必须按 runtime 的运行状态判定，
/// 而不是按 runtime 是否还活着。
fn operational_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    let view = ctx
        .state::<crate::assembly::RuntimeViewState>()
        .ok_or(Reject::Closed)?;
    if view.runtime.is_operational() {
        Ok(view.runtime.clone())
    } else {
        Err(Reject::Closed)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn http_request_ids_keep_the_zero_padded_lowercase_hex_shape() {
        for id in [0, 1, 0xabc, u64::MAX] {
            assert_eq!(&*super::http_request_id(id), format!("http-{id:016x}"));
        }
    }
}
