use super::admitted::{AdmittedResponse, RunningRequest, attach_request_guard, handler_panicked};
use super::client_source::Sources;
use super::deadline::{BodyFaultCell, DeadlineBody};
use super::error_page::{BrowserNav, negotiate_direct};
use super::etag::IfNoneMatch;
use super::grpc_stream::{GrpcDrain, MessageLimit, admission_rejected_response};
use super::handler_deadline::{HandlerClock, HandlerDeadline};
use super::long_response::EventStreamGate;
use super::trace::{http_span, inbound_request_id};
use crate::AppErr;
use crate::context::{HttpRequestGuard, HttpRequestLabels};
use crate::protocol::ws::{is_websocket_upgrade, websocket_admission_rejection};
use crate::server::{ConnectionProtocol, ConnectionReject, HttpListener, HttpTimeouts, Runtime};
use http_body::Body as HttpBody;
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{
    Body, BodyLimit, MatchedPath, Request, Response, Router, StatusCode, Version,
};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

/// 准入、request context 与 panic 收口直接写成原生中间件。
/// `BodyLimit` 由准入层写入，SecurityPlugin 与路由在内层覆盖它；准入层字节计数对全部路由生效，取较小值。
pub(crate) fn track_http_requests(
    router: Router,
    runtime: Arc<Runtime>,
    grpc: GrpcDrain,
    listener: HttpListener,
) -> Router {
    track_http_requests_with_body_limit(router, runtime, grpc, listener, None)
}

/// 独立 HTTP 监听可按监听单独覆写单请求体上限（`max_body_override`），未指定时沿用 `server.http.max_body_bytes`。
pub(crate) fn track_http_requests_with_body_limit(
    router: Router,
    runtime: Arc<Runtime>,
    grpc: GrpcDrain,
    listener: HttpListener,
    max_body_override: Option<usize>,
) -> Router {
    // 准入层按请求类型逐个截断字节数，extractor 层的上限取两类请求的较大者，gRPC 消息才不被它先挡住。
    let max_body = max_body_override
        .unwrap_or(runtime.limits.http_max_body_bytes)
        .max(runtime.limits.grpc.max_message_bytes);
    let sources = Sources::new(&runtime.plugin_state);
    router
        .layer(kxed_core::crypto::CookieLayer)
        .layer(HttpAdmissionLayer(Arc::new(Admission {
            sources,
            runtime,
            grpc,
            isolate_operations: matches!(listener, HttpListener::Business),
            operations_listener: matches!(listener, HttpListener::Operations),
            max_body_override,
            body_limit: BodyLimit(max_body),
        })))
}

#[derive(Clone)]
struct HttpAdmissionLayer(Arc<Admission>);

impl Middleware for HttpAdmissionLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let admission = Arc::clone(&self.0);
        BoxHttpService::from_fn(move |request: Request| {
            let admission = Arc::clone(&admission);
            let next = next.clone();
            admit_request(admission, next, request)
        })
    }
}

struct Admission {
    runtime: Arc<Runtime>,
    /// SSE 与流式 gRPC 的来源配额在 Security 之前判定，来源按 Security 生效的可信代理规则还原。
    sources: Sources,
    grpc: GrpcDrain,
    /// 只承载业务路由的端口在准入之前对 operations 路径回 404：慢读的 GET /metrics 不能耗尽与 management 端口共享的 operations 信号量，让那边的 /readyz 直接 503。
    isolate_operations: bool,
    /// management 监听上的每个路径都是运维请求：不占业务 permit，drain 期间仍可回答。
    operations_listener: bool,
    /// 独立 HTTP 监听单独指定的单请求体上限，未设置时沿用 `runtime.limits.http_max_body_bytes`。
    max_body_override: Option<usize>,
    /// 写入请求扩展的单请求体字节上限，空请求体跳过。
    body_limit: BodyLimit,
}

fn admit_request(
    admission: Arc<Admission>,
    inner: BoxHttpService,
    mut request: Request,
) -> AdmittedResponse<futures_util::future::BoxFuture<'static, Response>> {
    let shared = &*admission;
    let runtime = &shared.runtime;
    let path = request.uri().path();
    if shared.isolate_operations && is_operations_path(path) {
        return AdmittedResponse::finished(operations_not_found());
    }
    let probe = matches!(path, "/healthz" | "/readyz");
    let operations = shared.operations_listener || is_operations_path(path);
    let browser_nav = (!operations)
        .then(|| BrowserNav::extract(&request))
        .flatten();
    // 探针以外的运维请求（`/metrics`、`/stat`、`/inspect/*` 等）共用 scrape 通道，占不到留给探针的名额。
    let ticket = if probe {
        runtime.try_admit_http_operations()
    } else if operations {
        runtime.try_admit_metrics_scrape()
    } else {
        runtime.try_admit_http_request()
    };
    let ticket = match ticket {
        Ok(ticket) => ticket,
        Err(reject) => {
            if matches!(reject, kxed_runtime::fabric::Reject::Closed) && runtime.is_stopping() {
                runtime
                    .shutdown_metrics
                    .rejected(crate::server::metrics::shutdown::ShutdownSurface::Http);
            }
            return AdmittedResponse::finished(negotiate_direct(
                http_request_admission_rejection(),
                browser_nav.as_ref(),
            ));
        }
    };
    // 准入时刻只读一次时钟：request context、耗时直方图与 handler 期限共用这个起点。
    let admitted = tokio::time::Instant::now();
    let request_id =
        inbound_request_id(request.headers()).unwrap_or_else(|| runtime.next_request_id());
    let source = (!operations).then(|| shared.sources.of(&request)).flatten();
    let labels = HttpRequestLabels {
        method: request.method().clone(),
        route: request.extensions().get::<MatchedPath>().cloned(),
        inner_route: kxed_core::MatchedRouteSlot::default(),
        business: !operations,
        client_ip: source,
    };
    request.extensions_mut().insert(labels.inner_route.clone());
    let span = http_span(
        &request_id,
        labels.method.as_str(),
        labels.route(),
        request.headers(),
    );
    let bounds = request_bounds(runtime, &request, shared.max_body_override);
    let guard = HttpRequestGuard::new(
        runtime.clone(),
        ticket,
        request_id,
        span,
        labels,
        admitted.into_std(),
        bounds.timeouts.handler,
    );
    let browser_nav = browser_nav.map(|mut nav| {
        nav.request_id = Some(guard.request_id().to_owned());
        nav
    });
    if !operations && let Some(response) = shared.reject_admitted(&request) {
        let response = negotiate_direct(response, browser_nav.as_ref());
        return AdmittedResponse::finished(attach_request_guard(response, guard));
    }
    let streaming = match bounds.message_limit {
        None => None,
        Some(_) => match runtime.try_admit_connection(ConnectionProtocol::GrpcStream, source) {
            Ok(ticket) => Some(ticket),
            Err(reject) => {
                let response = admission_rejected_response(reject);
                return AdmittedResponse::finished(attach_request_guard(response, guard));
            }
        },
    };
    let context = guard.request_context();
    request.extensions_mut().insert(context.clone());
    let budget = streaming.is_none().then_some(&runtime.http_body_bytes);
    let (body_fault, clock) = bound_request_body(&mut request, &bounds, shared.body_limit, budget);
    let deadline = HandlerDeadline::new(bounds.timeouts.handler, admitted, clock, context);
    let event_stream = (streaming.is_none() && !operations).then(|| EventStreamGate::new(source));
    let grpc = streaming.map(|ticket| shared.grpc.stream(body_fault.clone(), ticket));
    let if_none_match = IfNoneMatch::of(&request);
    let called = std::panic::catch_unwind(AssertUnwindSafe(|| {
        guard.within_request(|| {
            kxed_core::within_handler(|| {
                let inner = inner.clone();
                Box::pin(async move { inner.call(request).await })
                    as futures_util::future::BoxFuture<'static, Response>
            })
        })
    }));
    match called {
        Ok(future) => AdmittedResponse::Running(Box::new(RunningRequest {
            future: Some(Box::pin(future)),
            guard: Some(guard),
            body_fault,
            deadline,
            grpc,
            event_stream,
            if_none_match,
            browser_nav,
        })),
        Err(_) => AdmittedResponse::finished(handler_panicked(guard, browser_nav.as_ref())),
    }
}

impl Admission {
    /// 停机与 WebSocket 连接槽耗尽时，已经计入准入的业务请求直接收口。
    /// 连接槽先按余量判断，绝大多数请求不必为 upgrade 再查一次请求头。
    fn reject_admitted(&self, request: &Request) -> Option<Response> {
        if !self.runtime.is_accepting() {
            if self.runtime.is_stopping() {
                self.runtime
                    .shutdown_metrics
                    .rejected(crate::server::metrics::shutdown::ShutdownSurface::Http);
            }
            return Some(not_accepting_traffic());
        }
        if self.runtime.connection_slots_may_be_exhausted()
            && is_websocket_upgrade(request.headers())
            && self
                .runtime
                .connection_slots_exhausted(ConnectionProtocol::WebSocket)
        {
            return Some(websocket_admission_rejection(ConnectionReject::Busy));
        }
        None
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
    body_limit: BodyLimit,
    budget: Option<&Arc<super::BodyBudget>>,
) -> (Option<Arc<BodyFaultCell>>, Option<Arc<HandlerClock>>) {
    if request.body().is_end_stream() {
        return (None, None);
    }
    request.extensions_mut().insert(body_limit);
    let fault = Arc::new(BodyFaultCell::default());
    let clock = HandlerClock::new();
    let body = std::mem::take(request.body_mut());
    let body = Body::new(DeadlineBody::new(
        body,
        bounds.timeouts,
        bounds.max_body,
        budget.cloned(),
        fault.clone(),
        clock.clone(),
    ));
    *request.body_mut() = match bounds.message_limit {
        Some(limit) => Body::new(MessageLimit::new(body, limit, fault.clone())),
        None => body,
    };
    (Some(fault), Some(clock))
}

/// gRPC 请求的请求体上限取 `server.http.grpc.max_message_bytes`；流式开启且连接为 HTTP/2 时不限总时长与累计字节，只留空闲期限，并按帧头逐条检查消息长度。
/// HTTP/1.1 请求不享有流式豁免，防止伪造 Content-Type 绕过全进程预算与超时。
fn request_bounds(
    runtime: &Runtime,
    request: &Request,
    max_body_override: Option<usize>,
) -> RequestBounds {
    let limits = &runtime.limits;
    let mut timeouts = limits.http_timeouts;
    if !crate::server::is_grpc(request.headers()) {
        return RequestBounds {
            max_body: max_body_override.unwrap_or(limits.http_max_body_bytes),
            timeouts,
            message_limit: None,
        };
    }
    if !limits.grpc.streaming || request.version() != Version::HTTP_2 {
        return RequestBounds {
            max_body: limits.grpc.max_message_bytes,
            timeouts,
            message_limit: None,
        };
    }
    timeouts.body_total = crate::server::MAX_HTTP_TIMEOUT_LIMIT;
    timeouts.handler = crate::server::MAX_HTTP_TIMEOUT_LIMIT;
    RequestBounds {
        max_body: usize::MAX,
        timeouts,
        message_limit: Some(limits.grpc.max_message_bytes),
    }
}

#[cold]
#[inline(never)]
fn http_request_admission_rejection() -> Response {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "application is not accepting HTTP requests",
    )
    .into_response()
}

#[cold]
#[inline(never)]
fn not_accepting_traffic() -> Response {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "application is not accepting traffic",
    )
    .into_response()
}

#[cold]
#[inline(never)]
fn operations_not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

fn is_operations_path(path: &str) -> bool {
    matches!(path, "/healthz" | "/readyz" | "/metrics")
}
