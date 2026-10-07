use super::deadline::{BodyFault, BodyFaultCell};
use super::grpc_stream::{cancelled_response, resource_exhausted_response, GrpcStream};
use super::handler_deadline::HandlerDeadline;
use crate::{AppErr, HttpRequestBody, HttpRequestGuard};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::convert::Infallible;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

pub(super) enum AdmittedResponse<F> {
    Finished(Option<Response>),
    Running {
        future: Option<Pin<Box<F>>>,
        guard: Option<HttpRequestGuard>,
        body_fault: Option<Arc<BodyFaultCell>>,
        deadline: HandlerDeadline,
        grpc: Option<GrpcStream>,
    },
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
        let (future, guard, body_fault, deadline, grpc) = match self.get_mut() {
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
                grpc,
            } => (future, guard, body_fault, deadline, grpc),
        };
        let active = guard
            .as_ref()
            .expect("HTTP response polled after completion");
        if grpc.as_mut().is_some_and(|grpc| grpc.cancelled(context)) {
            active.drop_in_handler_scope(future.take(), "request");
            let guard = guard.take().expect("HTTP request guard is present");
            return Poll::Ready(Ok(attach_request_guard(cancelled_response(), guard)));
        }
        let running = future
            .as_mut()
            .expect("HTTP response polled after completion");
        deadline.begin_poll();
        // hyper 不捕获 handler panic：不收口会中止整条连接，客户端只看到断连。
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| {
            active.within_request(|| {
                kxed_core::within_handler(|| {
                    kxed_core::timed_poll("http", || running.as_mut().poll(context))
                })
            })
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
            (Some(response), None) => Some(match grpc.take() {
                Some(grpc) => grpc.wrap(response),
                None => response,
            }),
            (None, _) => None,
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

pub(super) fn handler_panicked(guard: HttpRequestGuard) -> Response {
    guard.handler_panicked("request");
    attach_request_guard(
        AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "HTTP handler panicked").into_response(),
        guard,
    )
}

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
    };
    response.headers_mut().insert(
        axum::http::header::CONNECTION,
        axum::http::HeaderValue::from_static("close"),
    );
    response
}

pub(super) fn attach_request_guard(mut response: Response, guard: HttpRequestGuard) -> Response {
    let code = response.extensions().get::<kxed_core::AppErrCode>();
    guard.record_response(response.status(), code.map(kxed_core::AppErrCode::as_str));
    let request_id = axum::http::HeaderValue::from_str(guard.request_id())
        .expect("framework request IDs are valid HTTP header values");
    response
        .headers_mut()
        .insert(super::trace::X_REQUEST_ID, request_id);
    response.map(|body| axum::body::Body::new(HttpRequestBody::new(body, guard)))
}
