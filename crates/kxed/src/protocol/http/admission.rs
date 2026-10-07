use super::admitted::{attach_request_guard, handler_panicked, AdmittedResponse};
use super::deadline::{BodyFaultCell, DeadlineBody};
use super::grpc_stream::{GrpcDrain, MessageLimit};
use super::handler_deadline::{HandlerClock, HandlerDeadline};
use super::trace::{http_span, inbound_request_id, trace_parent};
use crate::protocol::ws::{is_websocket_upgrade, websocket_admission_rejection};
use crate::{
    AppErr, AxumRouter, ConnectionProtocol, ConnectionReject, HttpListener, HttpRequestGuard,
    HttpRequestLabels, HttpTimeouts, Runtime,
};
use axum::body::{Body, HttpBody};
use axum::extract::{DefaultBodyLimit, MatchedPath, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kxed_core::DeadlineSetCookie;
use std::convert::Infallible;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

/// 准入、request context 与 panic 收口直接写成 tower service：`from_fn` 每个请求都要克隆并装箱
/// 下游 service、再装箱两层 future，这里只为下游 future 装箱一次。
/// `DefaultBodyLimit` 在最外层，SecurityPlugin 与路由在内层覆盖它；准入层字节计数对全部路由生效，取较小值。
pub(crate) fn track_http_requests(
    router: AxumRouter,
    runtime: Arc<Runtime>,
    grpc: GrpcDrain,
    listener: HttpListener,
) -> AxumRouter {
    // 准入层按请求类型逐个截断字节数，extractor 层的上限取两类请求的较大者，gRPC 消息才不被它先挡住。
    let max_body = runtime
        .limits
        .http_max_body_bytes
        .max(runtime.limits.grpc.max_message_bytes);
    router
        .layer(DefaultBodyLimit::max(max_body))
        .layer(HttpAdmissionLayer {
            runtime,
            grpc,
            isolate_operations: matches!(listener, HttpListener::Business),
        })
}

#[derive(Clone)]
struct HttpAdmissionLayer {
    runtime: Arc<Runtime>,
    grpc: GrpcDrain,
    isolate_operations: bool,
}

impl<S> Layer<S> for HttpAdmissionLayer {
    type Service = HttpAdmission<S>;

    fn layer(&self, inner: S) -> Self::Service {
        HttpAdmission {
            inner,
            runtime: self.runtime.clone(),
            grpc: self.grpc.clone(),
            isolate_operations: self.isolate_operations,
        }
    }
}

#[derive(Clone)]
struct HttpAdmission<S> {
    inner: S,
    runtime: Arc<Runtime>,
    grpc: GrpcDrain,
    /// 只承载业务路由的端口在准入之前对 operations 路径回 404：慢读的 GET /metrics 不能耗尽与
    /// management 端口共享的 operations 信号量，让那边的 /readyz 直接 503。
    isolate_operations: bool,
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
        if operations && self.isolate_operations {
            return AdmittedResponse::finished(StatusCode::NOT_FOUND.into_response());
        }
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
        let bounds = request_bounds(&self.runtime, request.headers());
        request.extensions_mut().insert(guard.request_context());
        let set_cookie = DeadlineSetCookie::default();
        request.extensions_mut().insert(set_cookie.clone());
        let (body_fault, clock) = bound_request_body(&mut request, &bounds);
        let deadline = HandlerDeadline::new(bounds.timeouts.handler, clock, set_cookie);
        let grpc = bounds
            .message_limit
            .map(|_| self.grpc.stream(body_fault.clone()));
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
                grpc,
            },
            Err(_) => AdmittedResponse::finished(handler_panicked(guard)),
        }
    }
}

struct RequestBounds {
    max_body: usize,
    timeouts: HttpTimeouts,
    /// 只有流式 gRPC 才有：单条消息上限，取代累计字节上限。
    message_limit: Option<usize>,
}

/// 没有 body 的请求（绝大多数 GET 与探针）不包装，不为它们分配计时器。
fn bound_request_body(
    request: &mut Request,
    bounds: &RequestBounds,
) -> (Option<Arc<BodyFaultCell>>, Option<Arc<HandlerClock>>) {
    if request.body().is_end_stream() {
        return (None, None);
    }
    let fault = Arc::new(BodyFaultCell::default());
    let clock = HandlerClock::new();
    let body = std::mem::take(request.body_mut());
    let body = Body::new(DeadlineBody::new(
        body,
        bounds.timeouts,
        bounds.max_body,
        fault.clone(),
        clock.clone(),
    ));
    *request.body_mut() = match bounds.message_limit {
        Some(limit) => Body::new(MessageLimit::new(body, limit, fault.clone())),
        None => body,
    };
    (Some(fault), Some(clock))
}

/// gRPC 请求的请求体上限取 `server.http.grpc.max_message_bytes`；流式开启时不限总时长与累计字节，
/// 只留空闲期限，并按帧头逐条检查消息长度。
fn request_bounds(runtime: &Runtime, headers: &axum::http::HeaderMap) -> RequestBounds {
    let limits = &runtime.limits;
    let mut timeouts = limits.http_timeouts;
    if !crate::runtime::is_grpc(headers) {
        return RequestBounds {
            max_body: limits.http_max_body_bytes,
            timeouts,
            message_limit: None,
        };
    }
    if !limits.grpc.streaming {
        return RequestBounds {
            max_body: limits.grpc.max_message_bytes,
            timeouts,
            message_limit: None,
        };
    }
    timeouts.body_total = crate::runtime::MAX_HTTP_TIMEOUT_LIMIT;
    timeouts.handler = crate::runtime::MAX_HTTP_TIMEOUT_LIMIT;
    RequestBounds {
        max_body: usize::MAX,
        timeouts,
        message_limit: Some(limits.grpc.max_message_bytes),
    }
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
