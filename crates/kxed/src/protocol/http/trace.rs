use crate::log_window::KeyedLogWindow;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderName, Method, StatusCode};
use axum::response::Response;
use std::convert::Infallible;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

const MAX_INBOUND_REQUEST_ID_BYTES: usize = 128;
/// 与 5xx 日志同一窗口：持续变慢的路由每 10 秒一条，不挤掉其他路由的记录。
const SLOW_REQUEST_LOG_WINDOW: Duration = Duration::from_secs(10);
static SLOW_REQUEST_LOG: LazyLock<KeyedLogWindow> =
    LazyLock::new(|| KeyedLogWindow::new(SLOW_REQUEST_LOG_WINDOW));
/// 预先构造的头名：按 `&str` 查找每次都要重新解析一遍名字。
pub(crate) const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
const TRACEPARENT: HeaderName = HeaderName::from_static("traceparent");

/// LB 或上游服务给出的 `x-request-id` 原样沿用，跨服务日志才能按同一个 id 串起来。
/// 字符集限制保证它能原样写回响应头和日志，不能用来注入换行或分隔符。
pub(crate) fn inbound_request_id(headers: &HeaderMap) -> Option<Arc<str>> {
    let value = headers.get(X_REQUEST_ID)?.as_bytes();
    let valid = (1..=MAX_INBOUND_REQUEST_ID_BYTES).contains(&value.len())
        && value
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:/+=@-".contains(byte));
    valid.then(|| Arc::from(std::str::from_utf8(value).expect("validated ASCII")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TraceParent {
    pub(crate) trace_id: [u8; 16],
    pub(crate) parent_id: [u8; 8],
    /// W3C trace-flags，最低位为上游的采样决定。
    pub(crate) flags: u8,
}

/// W3C Trace Context version 00：`00-<32 hex>-<16 hex>-<2 hex>`，全零 id 无效。
pub(crate) fn trace_parent(headers: &HeaderMap) -> Option<TraceParent> {
    let value = headers.get(TRACEPARENT)?.to_str().ok()?.trim();
    let mut parts = value.split('-');
    let (version, trace, parent, flags) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || version != "00" || flags.len() != 2 {
        return None;
    }
    let [flags] = const_hex::decode_to_array::<_, 1>(flags).ok()?;
    let lowercase = |text: &str| !text.bytes().any(|byte| byte.is_ascii_uppercase());
    if !lowercase(trace) || !lowercase(parent) {
        return None;
    }
    let trace_id = (trace.len() == 32)
        .then(|| const_hex::decode_to_array::<_, 16>(trace).ok())
        .flatten()?;
    let parent_id = (parent.len() == 16)
        .then(|| const_hex::decode_to_array::<_, 8>(parent).ok())
        .flatten()?;
    if trace_id == [0; 16] || parent_id == [0; 8] {
        return None;
    }
    Some(TraceParent {
        trace_id,
        parent_id,
        flags,
    })
}

/// 每个 HTTP 请求一个 span，handler 的 poll、响应体与析构都在其中，日志自动带上 `request_id`。
/// span 被过滤掉时 `traceparent` 无处可记，不再解析。
#[cfg(not(feature = "otel"))]
pub(crate) fn http_span(
    request_id: &str,
    method: &str,
    route: &str,
    headers: &HeaderMap,
) -> tracing::Span {
    let span = tracing::info_span!(
        "http.request",
        request_id,
        method,
        route,
        trace_id = tracing::field::Empty,
        parent_id = tracing::field::Empty,
    );
    if !span.is_disabled() {
        record_trace_parent(&span, trace_parent(headers));
    }
    span
}

/// otel 构建额外带 semantic conventions 字段：`otel.name`、`otel.kind` 决定导出的 span 名与类型，
/// `http.response.status_code` 在响应产生时补记。
#[cfg(feature = "otel")]
pub(crate) fn http_span(
    request_id: &str,
    method: &str,
    route: &str,
    headers: &HeaderMap,
) -> tracing::Span {
    let trace = trace_parent(headers);
    let span = tracing::info_span!(
        "http.request",
        request_id,
        method,
        route,
        trace_id = tracing::field::Empty,
        parent_id = tracing::field::Empty,
        otel.name = format!("{method} {route}"),
        otel.kind = "server",
        http.request.method = method,
        http.route = route,
        http.response.status_code = tracing::field::Empty,
    );
    record_trace_parent(&span, trace);
    crate::telemetry::link(&span, trace);
    span
}

fn record_trace_parent(span: &tracing::Span, trace: Option<TraceParent>) {
    if let Some(trace) = trace {
        span.record("trace_id", const_hex::encode(trace.trace_id).as_str());
        span.record("parent_id", const_hex::encode(trace.parent_id).as_str());
    }
}

/// 一个业务请求到响应头的耗时，访问日志与慢请求日志共用。
pub(crate) struct Finished<'a> {
    pub(crate) method: &'a Method,
    pub(crate) route: &'a str,
    pub(crate) status: StatusCode,
    pub(crate) elapsed: Duration,
    pub(crate) request_id: &'a str,
}

impl Finished<'_> {
    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.elapsed.as_millis()).unwrap_or(u64::MAX)
    }
}

/// SecurityPlugin 把还原的 `ClientIp` 写进请求扩展，准入层在它外侧读不到；这一层套在业务路由最内侧取 handler 同一结论，
/// 把它抄到响应扩展上，访问日志在响应头产生时读取。
pub(crate) fn carry_client_ip(router: axum::Router) -> axum::Router {
    router.layer(CarryClientIpLayer)
}

#[derive(Clone, Copy)]
struct CarryClientIpLayer;

impl<S> tower_layer::Layer<S> for CarryClientIpLayer {
    type Service = CarryClientIp<S>;

    fn layer(&self, inner: S) -> Self::Service {
        CarryClientIp(inner)
    }
}

#[derive(Clone)]
struct CarryClientIp<S>(S);

impl<S> tower_service::Service<Request> for CarryClientIp<S>
where
    S: tower_service::Service<Request, Response = Response, Error = Infallible>,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Carried<S::Future>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.0.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let client = kxed_core::ClientIp::from_extensions(request.extensions());
        Carried {
            future: self.0.call(request),
            client,
        }
    }
}

pin_project_lite::pin_project! {
    struct Carried<F> {
        #[pin]
        future: F,
        client: Option<kxed_core::ClientIp>,
    }
}

impl<F> Future for Carried<F>
where
    F: Future<Output = Result<Response, Infallible>>,
{
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        let Ok(mut response) = std::task::ready!(this.future.poll(context));
        if let Some(client) = this.client.take() {
            response.extensions_mut().insert(client);
        }
        Poll::Ready(Ok(response))
    }
}

/// 逐请求的访问日志，target 固定为 `kxed::access`，`RUST_LOG=kxed::access=off` 单独关闭。
/// `client_ip` 与 handler 的 `ClientIp` 同一结论：SecurityPlugin 还原过来源时取它，否则是连接对端。
pub(crate) fn access(finished: &Finished<'_>, client_ip: Option<IpAddr>) {
    tracing::info!(
        target: "kxed::access",
        method = %finished.method,
        route = finished.route,
        status = finished.status.as_u16(),
        elapsed_ms = finished.elapsed_ms(),
        request_id = finished.request_id,
        client_ip = client_ip.map(tracing::field::display),
        "HTTP request completed"
    );
}

#[cold]
#[inline(never)]
pub(crate) fn slow_request(finished: &Finished<'_>, ended: Instant) {
    if let Some(suppressed) = SLOW_REQUEST_LOG.admit(finished.route, ended) {
        tracing::warn!(
            category = "http",
            method = %finished.method,
            route = finished.route,
            status = finished.status.as_u16(),
            elapsed_ms = finished.elapsed_ms(),
            request_id = finished.request_id,
            suppressed,
            "HTTP request exceeded server.http.slow_request_threshold"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(name: &'static str, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, value.parse().unwrap());
        headers
    }

    fn parse(value: &str) -> Option<TraceParent> {
        trace_parent(&headers("traceparent", value))
    }

    #[test]
    fn a_version_00_traceparent_is_parsed() {
        let parsed = parse("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").unwrap();
        assert_eq!(parsed.trace_id[0], 0x4b);
        assert_eq!(parsed.parent_id[7], 0xb7);
    }

    #[test]
    fn invalid_traceparents_are_ignored() {
        for value in [
            "ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4bf92f3577b34da6a3ce929d0e0e473-00f067aa0ba902b7-01",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-extra",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
        ] {
            assert_eq!(parse(value), None, "{value}");
        }
    }

    #[test]
    fn inbound_request_ids_are_kept_only_when_safe() {
        assert_eq!(
            inbound_request_id(&headers("x-request-id", "lb-42")).as_deref(),
            Some("lb-42")
        );
        assert_eq!(
            inbound_request_id(&headers("x-request-id", "has space")),
            None
        );
        let long = "a".repeat(MAX_INBOUND_REQUEST_ID_BYTES + 1);
        assert_eq!(inbound_request_id(&headers("x-request-id", &long)), None);
    }
}
