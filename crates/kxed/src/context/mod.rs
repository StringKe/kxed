pub(crate) mod delivery;

pub use delivery::Broadcast;
pub(crate) use delivery::{
    delivering_runtime, offline_command_process, operational, presence_runtime,
};

use crate::server::{HttpRequestAdmission, Runtime, UNMATCHED_ROUTE};
use bytes::Bytes;
use kxed_core::RequestContext;
use std::pin::Pin;
use std::sync::Arc;

/// `AppCtx` 由 kxed-core 拥有：只依赖 kernel 的 plugin 也能取到 state、config 与 identity。
pub use kxed_core::AppCtx;

/// 耗时直方图与 5xx 日志的标签：method 与匹配到的路由模板，没有匹配时为 `unmatched`。
pub(crate) struct HttpRequestLabels {
    pub(crate) method: kxed_core::http::Method,
    pub(crate) route: Option<kxed_core::http::MatchedPath>,
    /// 按 Host 分发的内层路由树匹配后回填，外层没有匹配时用它。
    pub(crate) inner_route: kxed_core::MatchedRouteSlot,
    /// 业务端口上的非运维请求；探针、抓取与管理端口的请求不写访问日志与慢请求日志。
    pub(crate) business: bool,
    /// 准入时按 `trusted_proxy` 还原的来源，访问日志用；运维请求不算。
    pub(crate) client_ip: Option<std::net::IpAddr>,
}

impl HttpRequestLabels {
    pub(crate) fn route(&self) -> &str {
        self.route
            .as_ref()
            .or_else(|| self.inner_route.get())
            .map_or(UNMATCHED_ROUTE, kxed_core::http::MatchedPath::as_str)
    }
}

pub(crate) struct HttpRequestGuard {
    runtime: Arc<Runtime>,
    request: RequestContext,
    span: tracing::Span,
    labels: HttpRequestLabels,
    started: std::time::Instant,
    /// handler panic 已作为 panic 事件上报，抑制随后的 500 重复上报。
    panicked: std::sync::atomic::AtomicBool,
    /// 计入了可插拔下游的活跃请求数，析构时对称减回。
    sink_active: bool,
    _admission: HttpRequestAdmission,
}

impl HttpRequestGuard {
    pub(crate) fn route(&self) -> &str {
        self.labels.route()
    }

    pub(crate) fn new(
        runtime: Arc<Runtime>,
        admission: HttpRequestAdmission,
        request_id: Arc<str>,
        span: tracing::Span,
        labels: HttpRequestLabels,
        started: std::time::Instant,
        handler_budget: std::time::Duration,
    ) -> Self {
        runtime.connections_added(1);
        // 等待请求体时 handler 期限暂停，这里不暂停，所以只会比 handler 期限早到，出站调用不会越过它。
        let request = RequestContext::cancellable_since(
            request_id,
            runtime.plugin_state.clone(),
            started,
            started.checked_add(handler_budget),
            labels.business,
        );
        Self {
            sink_active: crate::server::metrics::record_http_started(&labels.method),
            runtime,
            request,
            span,
            labels,
            started,
            panicked: std::sync::atomic::AtomicBool::new(false),
            _admission: admission,
        }
    }

    pub(crate) fn request_context(&self) -> RequestContext {
        self.request.clone()
    }

    pub(crate) fn request_id(&self) -> &str {
        self.request.request_id()
    }

    pub(crate) fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    pub(crate) fn runtime_arc(&self) -> Arc<Runtime> {
        self.runtime.clone()
    }

    /// 响应产生时取走并关闭 `ctx.after_response` 登记；运维请求与已关闭的队列为空。
    pub(crate) fn take_after_response(&self) -> Vec<kxed_core::AfterWork> {
        self.request.take_after_response()
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn handler_panicked(&self, handler: &'static str) {
        let _entered = self.span.enter();
        self.panicked
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.runtime
            .handler_panicked("http", handler, Some(self.request_id()));
    }

    /// 响应头产生时调用一次，`ended` 是 handler 返回响应头的时刻：计入状态码类别与耗时直方图，5xx 每个路由按窗口抽样写 warn。
    /// 日志只带 `AppErr` 的 code，不带 message：message 由业务填写，可能含用户数据。
    pub(crate) fn record_response(
        &self,
        response: &kxed_core::http::Response,
        ended: std::time::Instant,
    ) {
        let status = response.status();
        self.runtime.record_http_response(status);
        let route = self.labels.route();
        let elapsed = ended.saturating_duration_since(self.started);
        crate::server::metrics::record_http_duration(
            &self.runtime.http_latency,
            &self.labels.method,
            route,
            status,
            elapsed,
        );
        #[cfg(feature = "otel")]
        self.span
            .record("http.response.status_code", status.as_u16());
        if status.is_server_error() {
            self.server_error(response, ended);
        }
        if self.labels.business {
            crate::protocol::http::trace::response(&self.span, status, elapsed);
            let limits = &self.runtime.limits;
            let slow = limits.http_slow_request_threshold;
            let slow = !slow.is_zero() && elapsed > slow;
            if limits.http_access_log || slow {
                let _entered = self.span.enter();
                let finished = self.finished(status, elapsed);
                if limits.http_access_log {
                    crate::protocol::http::trace::access(&finished, self.labels.client_ip);
                }
                if slow {
                    crate::protocol::http::trace::slow_request(&finished, ended);
                }
            }
        }
    }

    fn finished(
        &self,
        status: kxed_core::http::StatusCode,
        elapsed: std::time::Duration,
    ) -> crate::protocol::http::trace::Finished<'_> {
        crate::protocol::http::trace::Finished {
            method: &self.labels.method,
            route: self.labels.route(),
            status,
            elapsed,
            request_id: self.request_id(),
        }
    }

    #[cold]
    #[inline(never)]
    fn server_error(&self, response: &kxed_core::http::Response, ended: std::time::Instant) {
        let status = response.status();
        let extensions = response.extensions();
        let code = extensions
            .get::<kxed_core::AppErrCode>()
            .map(kxed_core::AppErrCode::as_str);
        let route = self.labels.route();
        let _entered = self.span.enter();
        if !self.panicked.load(std::sync::atomic::Ordering::Relaxed) {
            let error = crate::protocol::http::error_report::ServerError {
                status,
                code,
                origin: extensions.get::<kxed_core::AppErrOrigin>().copied(),
            };
            crate::protocol::http::error_report::server_error(
                &self.labels.method,
                route,
                &error,
                self.request_id(),
            );
        }
        if let Some(suppressed) = self.runtime.http_error_log.admit_str(route, ended) {
            tracing::warn!(
                category = "http",
                status = status.as_u16(),
                method = %self.labels.method,
                route,
                code = code.unwrap_or("none"),
                request_id = self.request_id(),
                suppressed,
                "HTTP request ended with a server error"
            );
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn handler_timed_out(&self) {
        self.runtime
            .http_handler_timeouts
            .0
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(suppressed) = self
            .runtime
            .http_timeout_log
            .admit(std::time::Instant::now())
        {
            let _entered = self.span.enter();
            tracing::warn!(
                category = "http",
                status = "timeout",
                method = %self.labels.method,
                route = self.labels.route(),
                request_id = self.request_id(),
                suppressed,
                "HTTP handler did not finish before server.http.handler_timeout"
            );
        }
    }

    /// 在本请求的 span 与操作者作用域内同步执行，供逐次 poll 的 future 与响应体使用。
    pub(crate) fn within_request<R>(&self, run: impl FnOnce() -> R) -> R {
        let _entered = self.span.enter();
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

impl Drop for HttpRequestGuard {
    fn drop(&mut self) {
        self.request.cancel();
        self.runtime.connections_removed(1);
        if self.sink_active {
            crate::server::metrics::record_http_finished(&self.labels.method);
        }
    }
}

pub(crate) struct HttpRequestBody {
    inner: kxed_core::http::Body,
    guard: HttpRequestGuard,
}

impl HttpRequestBody {
    pub(crate) fn new(inner: kxed_core::http::Body, guard: HttpRequestGuard) -> Self {
        Self { inner, guard }
    }
}

impl http_body::Body for HttpRequestBody {
    type Data = Bytes;
    type Error = kxed_core::http::BoxError;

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
            std::task::Poll::Ready(Some(Err(Box::new(std::io::Error::other(
                "HTTP response body panicked",
            )))))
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
