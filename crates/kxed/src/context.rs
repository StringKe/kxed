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
        let request = RequestContext::cancellable(
            Arc::<str>::from(format!("http-{:016x}", id.0)),
            runtime.plugin_state.clone(),
        );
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
}

impl Drop for HttpRequestGuard {
    fn drop(&mut self) {
        self.request.cancel();
        self.runtime.connections_removed(1);
    }
}

pub(crate) struct HttpRequestBody {
    inner: axum::body::Body,
    _guard: HttpRequestGuard,
}

impl HttpRequestBody {
    pub(crate) fn new(inner: axum::body::Body, guard: HttpRequestGuard) -> Self {
        Self {
            inner,
            _guard: guard,
        }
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
        Pin::new(&mut this.inner).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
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
