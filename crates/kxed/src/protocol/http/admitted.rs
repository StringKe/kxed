use super::after_response::settle;
use super::deadline::{BodyFault, BodyFaultCell, BODY_BUDGET_EXHAUSTED};
use super::error_page::{negotiate_direct, BrowserNav};
use super::etag::IfNoneMatch;
use super::grpc_stream::{cancelled_response, resource_exhausted_response, GrpcStream};
use super::handler_deadline::HandlerDeadline;
use super::long_response::EventStreamGate;
use crate::context::{HttpRequestBody, HttpRequestGuard};
use crate::AppErr;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::convert::Infallible;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::time::Instant;

pub(super) enum AdmittedResponse<F> {
    Finished(Option<Response>),
    /// 在途请求的状态远大于已结束的响应，装箱后两种变体大小相近。
    Running(Box<RunningRequest<F>>),
}

pub(super) struct RunningRequest<F> {
    pub(super) future: Option<Pin<Box<F>>>,
    pub(super) guard: Option<HttpRequestGuard>,
    pub(super) body_fault: Option<Arc<BodyFaultCell>>,
    pub(super) deadline: HandlerDeadline,
    pub(super) grpc: Option<GrpcStream>,
    pub(super) event_stream: Option<EventStreamGate>,
    pub(super) if_none_match: Option<IfNoneMatch>,
    pub(super) browser_nav: Option<BrowserNav>,
}

impl<F> AdmittedResponse<F> {
    pub(super) fn finished(response: Response) -> Self {
        Self::Finished(Some(response))
    }
}

impl<F> Future for AdmittedResponse<F>
where
    F: Future<Output = Result<Response, Infallible>>,
{
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Self::Finished(response) = this {
            let response = response.take();
            return Poll::Ready(Ok(response.expect("HTTP response polled after completion")));
        }
        let Self::Running(request) = this else {
            unreachable!("a finished response returned above")
        };
        let RunningRequest {
            future,
            guard,
            body_fault,
            deadline,
            grpc,
            event_stream,
            if_none_match,
            browser_nav,
        } = &mut **request;
        let active = guard
            .as_ref()
            .expect("HTTP response polled after completion");
        if grpc.as_mut().is_some_and(|grpc| grpc.cancelled(context)) {
            discard(active);
            return Poll::Ready(Ok(grpc_cancelled(future, guard)));
        }
        let running = future
            .as_mut()
            .expect("HTTP response polled after completion");
        deadline.begin_poll();
        // 慢 poll 判定、耗时直方图与 handler 期限共用 poll 结束这一次时钟读取。
        let began = (!kxed_core::slow_poll_threshold().is_zero()).then(Instant::now);
        // hyper 不捕获 handler panic：不收口会中止整条连接，客户端只看到断连。
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| {
            active.within_request(|| kxed_core::within_handler(|| running.as_mut().poll(context)))
        }));
        let ended = Instant::now();
        if let Some(began) = began {
            kxed_core::observe_poll(
                "http",
                active.route(),
                ended.saturating_duration_since(began),
            );
        }
        let response = match polled {
            Ok(Poll::Pending) => {
                if !deadline.expired(context, ended) {
                    return Poll::Pending;
                }
                discard(active);
                return Poll::Ready(Ok(handler_timed_out(
                    future,
                    guard,
                    deadline,
                    browser_nav.as_ref(),
                )));
            }
            Ok(Poll::Ready(Ok(response))) => Some(response),
            Ok(Poll::Ready(Err(never))) => match never {},
            Err(_) => None,
        };
        active.drop_in_handler_scope(future.take(), "request");
        let response = match (response, body_fault.as_ref().and_then(|fault| fault.get())) {
            (Some(response), None) => Some(match grpc.take() {
                Some(grpc) => grpc.wrap(response),
                None => {
                    let response = revalidate(active, if_none_match.take(), response);
                    admit_event_stream(active, event_stream.take(), response)
                }
            }),
            (Some(response), Some(fault)) => {
                Some(body_faulted(active, response, fault, browser_nav.as_ref()))
            }
            (None, _) => None,
        };
        let guard = guard
            .take()
            .expect("HTTP request guard is present until completion");
        let status = response.as_ref().map(Response::status);
        let deferred = settle(status, &guard);
        Poll::Ready(Ok(match response {
            Some(response) => {
                let response = attach_request_guard_at(response, guard, ended.into_std());
                match deferred {
                    Some(deferred) => deferred.after_body(response),
                    None => response,
                }
            }
            None => handler_panicked(guard, browser_nav.as_ref()),
        }))
    }
}

/// 没有正常响应的路径（超时、取消、断连）不执行已登记的响应后任务。
fn discard(guard: &HttpRequestGuard) {
    settle(None, guard);
}

fn revalidate(
    guard: &HttpRequestGuard,
    if_none_match: Option<IfNoneMatch>,
    response: Response,
) -> Response {
    let Some(if_none_match) = if_none_match else {
        return response;
    };
    let (response, unsent) = if_none_match.revalidate(response);
    if let Some(unsent) = unsent {
        guard.drop_in_handler_scope(unsent, "request");
    }
    response
}

fn admit_event_stream(
    guard: &HttpRequestGuard,
    gate: Option<EventStreamGate>,
    response: Response,
) -> Response {
    let Some(gate) = gate else {
        return response;
    };
    match gate.admit(guard.runtime(), response) {
        Ok(response) => response,
        Err(refused) => {
            let (refused, rejection) = *refused;
            guard.drop_in_handler_scope(refused, "request");
            rejection
        }
    }
}

#[cold]
#[inline(never)]
fn grpc_cancelled<F>(
    future: &mut Option<Pin<Box<F>>>,
    guard: &mut Option<HttpRequestGuard>,
) -> Response {
    let guard = guard.take().expect("HTTP request guard is present");
    guard.drop_in_handler_scope(future.take(), "request");
    attach_request_guard(cancelled_response(), guard)
}

#[cold]
#[inline(never)]
fn handler_timed_out<F>(
    future: &mut Option<Pin<Box<F>>>,
    guard: &mut Option<HttpRequestGuard>,
    deadline: &HandlerDeadline,
    browser_nav: Option<&BrowserNav>,
) -> Response {
    let guard = guard.take().expect("HTTP request guard is present");
    guard.handler_timed_out();
    guard.drop_in_handler_scope(future.take(), "request");
    let response = negotiate_direct(deadline.timeout_response(), browser_nav);
    attach_request_guard(response, guard)
}

/// 各 handler 对读 body 失败的映射不同（axum extractor 回 400），超时、超限与预算耗尽统一映射为 408、413、503 并关闭连接（丢弃未读完的请求体）。
/// handler 自己已经回 413 时保留它的响应：路由可能为超限渲染了自己的页面。
#[cold]
#[inline(never)]
fn body_faulted(
    guard: &HttpRequestGuard,
    response: Response,
    fault: BodyFault,
    browser_nav: Option<&BrowserNav>,
) -> Response {
    if fault == BodyFault::TooLarge && response.status() == StatusCode::PAYLOAD_TOO_LARGE {
        return response;
    }
    guard.drop_in_handler_scope(response, "request");
    negotiate_direct(body_fault_response(fault), browser_nav)
}

/// 响应产生前被丢弃说明连接已断（客户端离开或停机取消），这类请求不进任何状态码类别，单独计数。
/// 与 task-local scope 的 future 一致：handler future 也在请求操作者作用域内析构。
impl<F> Drop for AdmittedResponse<F> {
    fn drop(&mut self) {
        let Self::Running(request) = self else {
            return;
        };
        if let RunningRequest {
            future,
            guard: Some(guard),
            ..
        } = &mut **request
        {
            guard.runtime().record_http_request_abandon();
            guard.drop_in_handler_scope(future.take(), "request");
            discard(guard);
        }
    }
}

#[cold]
#[inline(never)]
pub(super) fn handler_panicked(
    guard: HttpRequestGuard,
    browser_nav: Option<&BrowserNav>,
) -> Response {
    guard.handler_panicked("request");
    let response = negotiate_direct(
        AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "HTTP handler panicked").into_response(),
        browser_nav,
    );
    attach_request_guard(response, guard)
}

#[cold]
#[inline(never)]
fn body_fault_response(fault: BodyFault) -> Response {
    let mut response = match fault {
        BodyFault::TimedOut => (
            StatusCode::REQUEST_TIMEOUT,
            "HTTP request body was not received in time",
        )
            .into_response(),
        BodyFault::TooLarge => (
            StatusCode::PAYLOAD_TOO_LARGE,
            "HTTP request body exceeds server.http.max_body_bytes",
        )
            .into_response(),
        BodyFault::MessageTooLarge => return resource_exhausted_response(),
        BodyFault::BudgetExhausted => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, BODY_BUDGET_EXHAUSTED)
                .with_code("http_request_body_budget_exhausted")
                .into_response()
        }
    };
    response.headers_mut().insert(
        axum::http::header::CONNECTION,
        axum::http::HeaderValue::from_static("close"),
    );
    response
}

/// 框架直接给出的响应（拒绝、超时、panic）在这里读结束时刻；handler 正常返回的路径沿用 poll 结束的时刻。
pub(super) fn attach_request_guard(response: Response, guard: HttpRequestGuard) -> Response {
    attach_request_guard_at(response, guard, std::time::Instant::now())
}

fn attach_request_guard_at(
    mut response: Response,
    guard: HttpRequestGuard,
    ended: std::time::Instant,
) -> Response {
    guard.record_response(&response, ended);
    let request_id = axum::http::HeaderValue::from_str(guard.request_id())
        .expect("framework request IDs are valid HTTP header values");
    response
        .headers_mut()
        .insert(super::trace::X_REQUEST_ID, request_id);
    response.map(|body| axum::body::Body::new(HttpRequestBody::new(body, guard)))
}
