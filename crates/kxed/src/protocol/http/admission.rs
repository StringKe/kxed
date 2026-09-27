use crate::{AppErr, AxumRouter, HttpRequestBody, HttpRequestGuard, Runtime};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

pub(crate) fn track_http_requests(router: AxumRouter, runtime: Arc<Runtime>) -> AxumRouter {
    router.layer(axum::middleware::from_fn(
        move |mut request: Request, next: Next| {
            let runtime = runtime.clone();
            async move {
                let path = request.uri().path();
                let operations = is_operations_path(path);
                let admission = if path == "/metrics" {
                    runtime.try_admit_metrics_scrape()
                } else if operations {
                    runtime.try_admit_http_operations()
                } else {
                    runtime.try_admit_http_request()
                };
                let admission = match admission {
                    Ok(admission) => admission,
                    Err(_) => return http_request_admission_rejection(),
                };
                let guard = HttpRequestGuard::new(runtime, admission);
                if !operations && !guard.is_accepting() {
                    let response = (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "application is not accepting traffic",
                    )
                        .into_response();
                    return attach_request_guard(response, guard);
                }
                let context = guard.request_context();
                request.extensions_mut().insert(context.clone());
                let handled = kxed_core::audit::within_request(context, next.run(request));
                // hyper 不捕获 handler panic：不收口会中止整条连接，客户端只看到断连。
                let response = AssertUnwindSafe(handled)
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        guard.handler_panicked("request");
                        AppErr::message("HTTP handler panicked").into_response()
                    });
                attach_request_guard(response, guard)
            }
        },
    ))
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
