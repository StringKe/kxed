use super::deadline::{BodyFault, BodyFaultCell, DeadlineBody};
use super::handler_deadline::{HandlerClock, HandlerDeadline};
use super::trace::{http_span, inbound_request_id, trace_parent};
use crate::protocol::ws::{is_websocket_upgrade, websocket_admission_rejection};
use crate::{
    AppErr, AxumRouter, ConnectionProtocol, ConnectionReject, HttpRequestBody, HttpRequestGuard,
    HttpRequestLabels, HttpTimeouts, Runtime,
};
use axum::body::{Body, HttpBody};
use axum::extract::{DefaultBodyLimit, MatchedPath, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kxed_core::DeadlineSetCookie;
use std::convert::Infallible;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

/// 准入、request context 与 panic 收口直接写成 tower service：`from_fn` 每个请求都要克隆并装箱
/// 下游 service、再装箱两层 future，这里只为下游 future 装箱一次。
/// `DefaultBodyLimit` 在最外层，SecurityPlugin 与路由在内层覆盖它；准入层字节计数对全部路由生效，取较小值。
pub(crate) fn track_http_requests(router: AxumRouter, runtime: Arc<Runtime>) -> AxumRouter {
    // 准入层按请求类型逐个截断字节数，extractor 层的上限取两类请求的较大者，gRPC 消息才不被它先挡住。
    let max_body = runtime
        .limits
        .http_max_body_bytes
        .max(runtime.limits.grpc.max_message_bytes);
    router
        .layer(DefaultBodyLimit::max(max_body))
        .layer(HttpAdmissionLayer { runtime })
}

#[derive(Clone)]
struct HttpAdmissionLayer {
    runtime: Arc<Runtime>,
}

impl<S> Layer<S> for HttpAdmissionLayer {
    type Service = HttpAdmission<S>;

    fn layer(&self, inner: S) -> Self::Service {
        HttpAdmission {
            inner,
            runtime: self.runtime.clone(),
        }
    }
}

#[derive(Clone)]
struct HttpAdmission<S> {
    inner: S,
    runtime: Arc<Runtime>,
}

impl<S> Service<Request> for HttpAdmission<S>
where
    S: Service<Request, Response = Response, Error = Infallible>,
{
    type Response = Response;
    type Error = Infallible;
    type Future = AdmittedResponse<S::Future>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        let path = request.uri().path();
        let operations = is_operations_path(path);
        let admission = if path == "/metrics" {
            self.runtime.try_admit_metrics_scrape()
        } else if operations {
            self.runtime.try_admit_http_operations()
        } else {
            self.runtime.try_admit_http_request()
        };
        let Ok(admission) = admission else {
            return AdmittedResponse::finished(http_request_admission_rejection());
        };
        let request_id =
            inbound_request_id(request.headers()).unwrap_or_else(|| self.runtime.next_request_id());
        let labels = HttpRequestLabels {
            method: request.method().clone(),
            route: request.extensions().get::<MatchedPath>().cloned(),
        };
        let span = http_span(
            &request_id,
            labels.method.as_str(),
            labels.route(),
            trace_parent(request.headers()),
        );
        let guard =
            HttpRequestGuard::new(self.runtime.clone(), admission, request_id, span, labels);
        if !operations && !guard.is_accepting() {
            let response = AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "application is not accepting traffic",
            )
            .into_response();
            return AdmittedResponse::finished(attach_request_guard(response, guard));
        }
        if !operations
            && is_websocket_upgrade(request.headers())
            && self
                .runtime
                .connection_slots_exhausted(ConnectionProtocol::WebSocket)
        {
            let response = websocket_admission_rejection(ConnectionReject::Busy);
            return AdmittedResponse::finished(attach_request_guard(response, guard));
        }
        let (max_body, timeouts) = request_bounds(&self.runtime, request.headers());
        request.extensions_mut().insert(guard.request_context());
        let set_cookie = DeadlineSetCookie::default();
        request.extensions_mut().insert(set_cookie.clone());
        let (body_fault, clock) = bound_request_body(&mut request, timeouts, max_body);
        let deadline = HandlerDeadline::new(timeouts.handler, clock, set_cookie);
        let inner = &mut self.inner;
        let called = std::panic::catch_unwind(AssertUnwindSafe(|| {
            guard.within_request(|| kxed_core::within_handler(|| inner.call(request)))
        }));
        match called {
            Ok(future) => AdmittedResponse::Running {
                future: Some(Box::pin(future)),
                guard: Some(guard),
                body_fault,
                deadline,
            },
            Err(_) => AdmittedResponse::finished(handler_panicked(guard)),
        }
    }
}

enum AdmittedResponse<F> {
    Finished(Option<Response>),
    Running {
        future: Option<Pin<Box<F>>>,
        guard: Option<HttpRequestGuard>,
        body_fault: Option<Arc<BodyFaultCell>>,
        deadline: HandlerDeadline,
    },
}

impl<F> AdmittedResponse<F> {
    fn finished(response: Response) -> Self {
        Self::Finished(Some(response))
    }
}

impl<F> Future for AdmittedResponse<F>
where
    F: Future<Output = Result<Response, Infallible>>,
{
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let (future, guard, body_fault, deadline) = match self.get_mut() {
            Self::Finished(response) => {
                return Poll::Ready(Ok(response
                    .take()
                    .expect("HTTP response polled after completion")))
            }
            Self::Running {
                future,
                guard,
                body_fault,
                deadline,
            } => (future, guard, body_fault, deadline),
        };
        let active = guard
            .as_ref()
            .expect("HTTP response polled after completion");
        let running = future
            .as_mut()
            .expect("HTTP response polled after completion");
        deadline.begin_poll();
        // hyper 不捕获 handler panic：不收口会中止整条连接，客户端只看到断连。
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| {
            active.within_request(|| kxed_core::within_handler(|| running.as_mut().poll(context)))
        }));
        let response = match polled {
            Ok(Poll::Pending) => {
                if !deadline.expired(context) {
                    return Poll::Pending;
                }
                active.handler_timed_out();
                active.drop_in_handler_scope(future.take(), "request");
                let guard = guard.take().expect("HTTP request guard is present");
                return Poll::Ready(Ok(attach_request_guard(deadline.timeout_response(), guard)));
            }
            Ok(Poll::Ready(Ok(response))) => Some(response),
            Ok(Poll::Ready(Err(never))) => match never {},
            Err(_) => None,
        };
        active.drop_in_handler_scope(future.take(), "request");
        // 各 handler 对读 body 失败的映射不同（axum extractor 回 400），超时与超限统一改回 408、413 并关闭连接，残留请求体不再读取。
        // handler 自己已经回 413 时保留它的响应：路由可能为超限渲染了自己的页面。
        let fault = body_fault.as_ref().and_then(|fault| fault.get());
        let response = match (response, fault) {
            (Some(response), Some(BodyFault::TooLarge))
                if response.status() == StatusCode::PAYLOAD_TOO_LARGE =>
            {
                Some(response)
            }
            (Some(response), Some(fault)) => {
                active.drop_in_handler_scope(response, "request");
                Some(body_fault_response(fault))
            }
            (other, _) => other,
        };
        let guard = guard
            .take()
            .expect("HTTP request guard is present until completion");
        Poll::Ready(Ok(match response {
            Some(response) => attach_request_guard(response, guard),
            None => handler_panicked(guard),
        }))
    }
}

/// 响应产生前被丢弃说明连接已断（客户端离开或停机取消），这类请求不进任何状态码类别，单独计数。
/// 与 task-local scope 的 future 一致：handler future 也在请求操作者作用域内析构。
impl<F> Drop for AdmittedResponse<F> {
    fn drop(&mut self) {
        if let Self::Running {
            future,
            guard: Some(guard),
            ..
        } = self
        {
            guard.abandoned();
            guard.drop_in_handler_scope(future.take(), "request");
        }
    }
}

fn handler_panicked(guard: HttpRequestGuard) -> Response {
    guard.handler_panicked("request");
    attach_request_guard(
        AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "HTTP handler panicked").into_response(),
        guard,
    )
}

/// 没有 body 的请求（绝大多数 GET 与探针）不包装，不为它们分配计时器。
fn bound_request_body(
    request: &mut Request,
    timeouts: HttpTimeouts,
    max_body: usize,
) -> (Option<Arc<BodyFaultCell>>, Option<Arc<HandlerClock>>) {
    if request.body().is_end_stream() {
        return (None, None);
    }
    let fault = Arc::new(BodyFaultCell::default());
    let clock = HandlerClock::new();
    let body = std::mem::take(request.body_mut());
    *request.body_mut() = Body::new(DeadlineBody::new(
        body,
        timeouts,
        max_body,
        fault.clone(),
        clock.clone(),
    ));
    (Some(fault), Some(clock))
}

/// gRPC 请求的请求体上限取 `server.http.grpc.max_message_bytes`；流式开启时总期限放到上限，只留空闲期限。
fn request_bounds(runtime: &Runtime, headers: &axum::http::HeaderMap) -> (usize, HttpTimeouts) {
    let limits = &runtime.limits;
    let mut timeouts = limits.http_timeouts;
    if !crate::runtime::is_grpc(headers) {
        return (limits.http_max_body_bytes, timeouts);
    }
    if limits.grpc.streaming {
        timeouts.body_total = crate::runtime::MAX_HTTP_TIMEOUT_LIMIT;
        timeouts.handler = crate::runtime::MAX_HTTP_TIMEOUT_LIMIT;
    }
    (limits.grpc.max_message_bytes, timeouts)
}

fn body_fault_response(fault: BodyFault) -> Response {
    let mut response = match fault {
        BodyFault::TimedOut => (
            StatusCode::REQUEST_TIMEOUT,
            "HTTP request body was not received in time",
        ),
        BodyFault::TooLarge => (
            StatusCode::PAYLOAD_TOO_LARGE,
            "HTTP request body exceeds server.http.max_body_bytes",
        ),
    }
    .into_response();
    response.headers_mut().insert(
        axum::http::header::CONNECTION,
        axum::http::HeaderValue::from_static("close"),
    );
    response
}

fn http_request_admission_rejection() -> Response {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "application is not accepting HTTP requests",
    )
    .into_response()
}

fn is_operations_path(path: &str) -> bool {
    matches!(path, "/healthz" | "/readyz" | "/metrics")
}

fn attach_request_guard(mut response: Response, guard: HttpRequestGuard) -> Response {
    let code = response.extensions().get::<kxed_core::AppErrCode>();
    guard.record_response(response.status(), code.map(kxed_core::AppErrCode::as_str));
    let request_id = axum::http::HeaderValue::from_str(guard.request_id())
        .expect("framework request IDs are valid HTTP header values");
    response.headers_mut().insert("x-request-id", request_id);
    response.map(|body| axum::body::Body::new(HttpRequestBody::new(body, guard)))
}
