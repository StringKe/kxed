use kxed_core::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderName, HeaderValue};

const JS_CONTENT_TYPE: HeaderValue =
    HeaderValue::from_static("application/javascript; charset=utf-8");
const NO_CACHE: HeaderValue = HeaderValue::from_static("no-cache");
const SERVICE_WORKER_ALLOWED: HeaderName = HeaderName::from_static("service-worker-allowed");

/// 构造 Service Worker 脚本响应：下发 `application/javascript; charset=utf-8`、`Cache-Control: no-cache` 与可选 `Service-Worker-Allowed` 头。
pub fn service_worker_response(js_body: impl Into<String>, scope: Option<&str>) -> Response {
    let mut response = (
        [(CONTENT_TYPE, JS_CONTENT_TYPE), (CACHE_CONTROL, NO_CACHE)],
        js_body.into(),
    )
        .into_response();
    if let Some(scope) = scope
        && let Ok(value) = HeaderValue::from_str(scope)
    {
        response.headers_mut().insert(SERVICE_WORKER_ALLOWED, value);
    }
    response
}
