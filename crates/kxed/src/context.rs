use crate::events::{broadcast_with_runtime, push_with_runtime};
use crate::runtime::{HttpRequestAdmission, Runtime, UNMATCHED_ROUTE};
use bytes::Bytes;
use kxed_core::{PushError, RequestContext};
use kxed_event::Event;
use kxed_fabric::{Reject, Uid};
use kxed_presence::{TopicMembers, TopicMembersError};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// `AppCtx` 由 kxed-core 拥有：只依赖 kernel 的 plugin 也能取到 state、config 与 identity。
pub use kxed_core::AppCtx;

/// 耗时直方图与 5xx 日志的标签：method 与匹配到的路由模板，没有匹配时为 `unmatched`。
pub(crate) struct HttpRequestLabels {
    pub(crate) method: axum::http::Method,
    pub(crate) route: Option<axum::extract::MatchedPath>,
}

impl HttpRequestLabels {
    pub(crate) fn route(&self) -> &str {
        self.route
            .as_ref()
            .map_or(UNMATCHED_ROUTE, axum::extract::MatchedPath::as_str)
    }
}

pub(crate) struct HttpRequestGuard {
    runtime: Arc<Runtime>,
    request: RequestContext,
    span: tracing::Span,
    labels: HttpRequestLabels,
    started: std::time::Instant,
    /// 计入了 OTel `http.server.active_requests`，析构时对称减回。
    #[cfg(feature = "otel")]
    otel_active: bool,
    _admission: HttpRequestAdmission,
}

impl HttpRequestGuard {
    pub(crate) fn new(
        runtime: Arc<Runtime>,
        admission: HttpRequestAdmission,
        request_id: Arc<str>,
        span: tracing::Span,
        labels: HttpRequestLabels,
        started: std::time::Instant,
    ) -> Self {
        runtime.connections_added(1);
        let request =
            RequestContext::cancellable_since(request_id, runtime.plugin_state.clone(), started);
        Self {
            #[cfg(feature = "otel")]
            otel_active: crate::telemetry::http_metrics::request_started(&labels.method),
            runtime,
            request,
            span,
            labels,
            started,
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

    #[cold]
    #[inline(never)]
    pub(crate) fn handler_panicked(&self, handler: &'static str) {
        let _entered = self.span.enter();
        self.runtime
            .handler_panicked("http", handler, Some(self.request_id()));
    }

    /// 响应头产生时调用一次，`ended` 是 handler 返回响应头的时刻：计入状态码类别与耗时直方图，
    /// 5xx 每个路由按窗口抽样写 warn。日志只带 `AppErr` 的 code，不带 message：message 由业务填写，可能含用户数据。
    pub(crate) fn record_response(
        &self,
        status: axum::http::StatusCode,
        code: Option<&str>,
        ended: std::time::Instant,
    ) {
        self.runtime.record_http_response(status);
        let route = self.labels.route();
        let elapsed = ended.saturating_duration_since(self.started);
        self.runtime
            .http_latency
            .record(&self.labels.method, route, status, elapsed);
        #[cfg(feature = "otel")]
        {
            self.span
                .record("http.response.status_code", status.as_u16());
            crate::telemetry::http_metrics::record_duration(
                &self.labels.method,
                route,
                status,
                elapsed,
            );
        }
        if status.is_server_error() {
            self.server_error(status, code, ended);
        }
    }

    #[cold]
    #[inline(never)]
    fn server_error(
        &self,
        status: axum::http::StatusCode,
        code: Option<&str>,
        ended: std::time::Instant,
    ) {
        let route = self.labels.route();
        if let Some(suppressed) = self.runtime.http_error_log.admit(route, ended) {
            let _entered = self.span.enter();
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
        #[cfg(feature = "otel")]
        if self.otel_active {
            crate::telemetry::http_metrics::request_finished(&self.labels.method);
        }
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

/// 推送依赖 facade 的连接 runtime，进不了 kernel 的 `AppCtx`：facade 用扩展 trait 补回
/// 面向 uid 与 topic 的类型化投递。
pub trait AppCtxPush {
    /// 推给该 uid 的全部在线连接，`Ok(false)` 表示此刻没有在线连接（不是错误）。已知 owner 时只入队不等确认，`Ok(true)` 不代表客户端已收到；route 为空的收敛期才向候选扇出并最多等 1 秒确认。
    /// # Errors
    /// `PushError::Unconfirmed` 是收敛期等确认超时或断连，帧可能已送达，不能自动重发；`Rejected` 表示确定没有送达（满载、超限、关闭），不包括离线。
    fn push<E: Event>(
        &self,
        uid: impl Into<Uid>,
        event: E,
    ) -> impl Future<Output = std::result::Result<bool, PushError>> + Send + 'static;

    /// # Errors
    /// 只有没有任何目标接纳时返回 `BroadcastError::Rejected`；部分目标被拒时返回 `Ok`，被拒部分计入指标并写 warn。
    fn broadcast<E: Event>(
        &self,
        topic: &str,
        event: E,
    ) -> std::result::Result<(), kxed_presence::BroadcastError>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPush for C {
    fn push<E: Event>(
        &self,
        uid: impl Into<Uid>,
        event: E,
    ) -> impl Future<Output = std::result::Result<bool, PushError>> + Send + 'static {
        push_with_runtime(operational_runtime(self.as_ref()), uid.into(), &event)
    }

    fn broadcast<E: Event>(
        &self,
        topic: &str,
        event: E,
    ) -> std::result::Result<(), kxed_presence::BroadcastError> {
        broadcast_with_runtime(&operational_runtime(self.as_ref())?, topic, &event)
    }
}

/// 在线查询读本进程的 Presence 表副本；集群视图最终一致，语义见 capabilities/presence/README.md「在线查询」。
/// runtime 不在运行状态时一律按无人在线返回。
pub trait AppCtxPresence {
    fn is_online(&self, uid: impl Into<Uid>) -> bool;
    fn is_online_local(&self, uid: impl Into<Uid>) -> bool;
    fn online_count(&self) -> usize;
    /// 只有本进程视图，按连接计数；集群级成员列表用 [`Self::topic_members`]。
    fn local_topic_member_count(&self, topic: &str) -> usize;
    /// 集群级 topic 成员 uid（去重、按字节序，至多 `limit` 个，`limit` 取 1..=1024）。本进程部分强一致，
    /// 远端是各 live 成员应答那一刻的视图；2 秒内没应答的成员计入 `unreachable`。runtime 不可用时返回空结果。
    fn topic_members(
        &self,
        topic: &str,
        limit: usize,
    ) -> impl Future<Output = Result<TopicMembers, TopicMembersError>> + Send;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPresence for C {
    fn is_online(&self, uid: impl Into<Uid>) -> bool {
        operational_runtime(self.as_ref())
            .is_ok_and(|runtime| runtime.presence.is_online(&uid.into()))
    }

    fn is_online_local(&self, uid: impl Into<Uid>) -> bool {
        operational_runtime(self.as_ref())
            .is_ok_and(|runtime| runtime.presence.is_online_local(&uid.into()))
    }

    fn online_count(&self) -> usize {
        operational_runtime(self.as_ref()).map_or(0, |runtime| runtime.presence.online_count())
    }

    fn local_topic_member_count(&self, topic: &str) -> usize {
        operational_runtime(self.as_ref()).map_or(0, |runtime| {
            runtime.topics.snapshot(topic).connections().len()
        })
    }

    fn topic_members(
        &self,
        topic: &str,
        limit: usize,
    ) -> impl Future<Output = Result<TopicMembers, TopicMembersError>> + Send {
        let runtime = operational_runtime(self.as_ref()).ok();
        async move {
            let Some(runtime) = runtime else {
                return Ok(TopicMembers::default());
            };
            let deadline = kxed_presence::TOPIC_MEMBERS_DEADLINE;
            runtime
                .presence
                .topic_members(topic, &*runtime, limit, deadline)
                .await
        }
    }
}

/// `AppState` 在停机后仍然可达，所以投递必须按 runtime 的运行状态判定，
/// 而不是按 runtime 是否还活着。
pub(crate) fn operational_runtime(ctx: &AppCtx) -> std::result::Result<Arc<Runtime>, Reject> {
    let view = ctx
        .state::<crate::assembly::RuntimeViewState>()
        .ok_or(Reject::Closed)?;
    if view.runtime.is_operational() {
        Ok(view.runtime.clone())
    } else {
        Err(Reject::Closed)
    }
}
