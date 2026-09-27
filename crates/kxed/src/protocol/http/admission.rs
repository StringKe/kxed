use crate::{AppErr, AxumRouter, HttpRequestBody, HttpRequestGuard, Runtime};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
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
pub(crate) fn track_http_requests(router: AxumRouter, runtime: Arc<Runtime>) -> AxumRouter {
    router.layer(HttpAdmissionLayer { runtime })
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
        let guard = HttpRequestGuard::new(self.runtime.clone(), admission);
        if !operations && !guard.is_accepting() {
            let response = (
                StatusCode::SERVICE_UNAVAILABLE,
                "application is not accepting traffic",
            )
                .into_response();
            return AdmittedResponse::finished(attach_request_guard(response, guard));
        }
        request.extensions_mut().insert(guard.request_context());
        let inner = &mut self.inner;
        let called = std::panic::catch_unwind(AssertUnwindSafe(|| {
            guard.within_request(|| inner.call(request))
        }));
        match called {
            Ok(future) => AdmittedResponse::Running {
                future: Some(Box::pin(future)),
                guard: Some(guard),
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
        let (future, guard) = match self.get_mut() {
            Self::Finished(response) => {
                return Poll::Ready(Ok(response
                    .take()
                    .expect("HTTP response polled after completion")))
            }
            Self::Running { future, guard } => (future, guard),
        };
        let active = guard
            .as_ref()
            .expect("HTTP response polled after completion");
        let running = future
            .as_mut()
            .expect("HTTP response polled after completion");
        // hyper 不捕获 handler panic：不收口会中止整条连接，客户端只看到断连。
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| {
            active.within_request(|| running.as_mut().poll(context))
        }));
        let response = match polled {
            Ok(Poll::Pending) => return Poll::Pending,
            Ok(Poll::Ready(Ok(response))) => Some(response),
            Ok(Poll::Ready(Err(never))) => match never {},
            Err(_) => None,
        };
        let finished = future.take();
        active.within_request(|| drop(finished));
        let guard = guard
            .take()
            .expect("HTTP request guard is present until completion");
        Poll::Ready(Ok(match response {
            Some(response) => attach_request_guard(response, guard),
            None => handler_panicked(guard),
        }))
    }
}

/// 与 task-local scope 的 future 一致：客户端断开时 handler future 也在请求操作者作用域内析构。
impl<F> Drop for AdmittedResponse<F> {
    fn drop(&mut self) {
        if let Self::Running {
            future,
            guard: Some(guard),
        } = self
        {
            let future = future.take();
            guard.within_request(|| drop(future));
        }
    }
}

fn handler_panicked(guard: HttpRequestGuard) -> Response {
    guard.handler_panicked("request");
    attach_request_guard(
        AppErr::message("HTTP handler panicked").into_response(),
        guard,
    )
}

fn http_request_admission_rejection() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "application is not accepting HTTP requests",
    )
        .into_response()
}

fn is_operations_path(path: &str) -> bool {
    matches!(path, "/healthz" | "/readyz" | "/metrics")
}

fn attach_request_guard(mut response: Response, guard: HttpRequestGuard) -> Response {
    let request_id = axum::http::HeaderValue::from_str(guard.request_id())
        .expect("framework request IDs are valid HTTP header values");
    response.headers_mut().insert("x-request-id", request_id);
    response.map(|body| axum::body::Body::new(HttpRequestBody::new(body, guard)))
}
