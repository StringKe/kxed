//! 零配置浏览器默认 HTML 错误协商：未登记自定义 `HttpStage::ErrorPages` 时，对浏览器导航请求
//! （`GET`/`HEAD`、`Accept` 明确偏好 `text/html`、非 API/RPC/运维路径）把非 HTML 4xx/5xx 响应
//! 渲染成自包含的极简 HTML 兜底页；API、XHR 与 JSON 请求保持原始响应零破坏。

mod render;

use super::trace::X_REQUEST_ID;
use crate::protocol::ws::is_websocket_upgrade;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::Response;
use axum::Router as AxumRouter;
use kxed_core::{AppErrCode, RequestContext};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

/// 在 `maintenance::guard` 外侧安装默认 HTML 错误协商层，仅在未配置 `HttpStage::ErrorPages` 时启用。
pub(crate) fn layer(router: AxumRouter) -> AxumRouter {
    router.layer(HtmlErrorFallbackLayer)
}

/// 浏览器导航请求信息，在进入下游前一次性提取，不保留整个 `Request`。
#[derive(Clone, Debug)]
pub(crate) struct BrowserNav {
    pub(crate) head_only: bool,
    pub(crate) retry_path: String,
    pub(crate) request_id: Option<String>,
}

impl BrowserNav {
    pub(crate) fn extract(request: &Request) -> Option<Self> {
        let path = request.uri().path();
        if !is_browser_navigation(request.method(), path, request.headers()) {
            return None;
        }
        let retry_path = request
            .uri()
            .path_and_query()
            .map_or_else(|| path.to_owned(), |pq| pq.as_str().to_owned());
        let request_id = request
            .extensions()
            .get::<RequestContext>()
            .map(|ctx| ctx.request_id().to_owned());
        Some(Self {
            head_only: *request.method() == Method::HEAD,
            retry_path,
            request_id,
        })
    }
}

/// 仅对非 API/RPC/运维路径的 `GET`/`HEAD` 且 `Accept` 明确偏好 `text/html` 的浏览器导航请求生效。
pub(crate) fn is_browser_navigation(method: &Method, path: &str, headers: &HeaderMap) -> bool {
    matches!(*method, Method::GET | Method::HEAD)
        && !is_non_page_path(path)
        && !is_websocket_upgrade(headers)
        && prefers_html(headers)
}

/// 若响应是尚未渲染为 HTML 的 4xx/5xx 错误，按浏览器导航上下文替换为自包含 HTML 兜底页。
pub(crate) fn negotiate_response(mut response: Response, nav: Option<&BrowserNav>) -> Response {
    if !replaceable(&response) {
        return response;
    }
    let Some(nav) = nav else {
        return response;
    };
    response
        .headers_mut()
        .append(VARY, HeaderValue::from_static("accept"));
    replace(response, nav)
}

/// `HttpAdmission` 自身短路的错误响应（panic/超时/超限/准入拒绝）在返回前同样协商。
pub(crate) fn negotiate_direct(response: Response, nav: Option<&BrowserNav>) -> Response {
    negotiate_response(response, nav)
}

fn replace(response: Response, nav: &BrowserNav) -> Response {
    let status = response.status();
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(AppErrCode::as_str);
    let header_rid = response
        .headers()
        .get(X_REQUEST_ID)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let request_id = nav.request_id.as_deref().or(header_rid.as_deref());
    let body = if nav.head_only {
        Body::empty()
    } else {
        Body::from(render::render_html(
            status,
            code,
            &nav.retry_path,
            request_id,
        ))
    };
    let (mut parts, _unsent) = response.into_parts();
    parts.headers.remove(CONTENT_LENGTH);
    parts.headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    Response::from_parts(parts, body)
}

fn replaceable(response: &Response) -> bool {
    let status = response.status();
    if !status.is_client_error() && !status.is_server_error() {
        return false;
    }
    !is_html_content_type(response.headers())
}

fn is_html_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            let media = value.split(';').next().unwrap_or_default().trim();
            media.eq_ignore_ascii_case("text/html")
        })
}

fn is_non_page_path(path: &str) -> bool {
    matches!(path, "/healthz" | "/readyz" | "/metrics" | "/stat")
        || path == "/_rpc"
        || path.starts_with("/_rpc/")
        || path == "/_livecell"
        || path.starts_with("/_livecell/")
        || path == "/api"
        || path.starts_with("/api/")
        || path == "/inspect"
        || path.starts_with("/inspect/")
}

/// `text/html` 的 q 值不低于其他任何具体媒体类型时才算首选；通配（`*/*`、`text/*`）不参与比较。
pub(crate) fn prefers_html(headers: &HeaderMap) -> bool {
    let (mut html, mut other) = (0.0_f32, 0.0_f32);
    let items = headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','));
    for item in items {
        let mut parts = item.split(';');
        let media = parts.next().unwrap_or_default().trim();
        let quality = parts
            .filter_map(|parameter| {
                let (name, value) = parameter.split_once('=')?;
                name.trim().eq_ignore_ascii_case("q").then(|| value.trim())
            })
            .find_map(|value| value.parse::<f32>().ok())
            .unwrap_or(1.0);
        if media.eq_ignore_ascii_case("text/html") {
            html = html.max(quality);
        } else if !media.is_empty() && !media.ends_with("/*") {
            other = other.max(quality);
        }
    }
    html > 0.0 && html >= other
}

#[derive(Clone)]
struct HtmlErrorFallbackLayer;

impl<S> Layer<S> for HtmlErrorFallbackLayer {
    type Service = HtmlErrorFallback<S>;

    fn layer(&self, inner: S) -> Self::Service {
        HtmlErrorFallback { inner }
    }
}

#[derive(Clone)]
struct HtmlErrorFallback<S> {
    inner: S,
}

impl<S> Service<Request> for HtmlErrorFallback<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let nav = BrowserNav::extract(&request);
        let fut = self.inner.call(request);
        Box::pin(async move {
            let response = fut.await?;
            Ok(negotiate_response(response, nav.as_ref()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::ACCEPT;
    use axum::http::StatusCode;

    fn accept(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, value.parse().unwrap());
        headers
    }

    #[test]
    fn browser_navigation_negotiation_filters_methods_paths_and_accept() {
        let browser = accept("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8");
        assert!(is_browser_navigation(&Method::GET, "/dashboard", &browser));
        assert!(is_browser_navigation(&Method::HEAD, "/", &browser));
        assert!(!is_browser_navigation(
            &Method::POST,
            "/dashboard",
            &browser
        ));
        assert!(!is_browser_navigation(&Method::GET, "/_rpc/ping", &browser));
        assert!(!is_browser_navigation(&Method::GET, "/api/users", &browser));
        assert!(!is_browser_navigation(
            &Method::GET,
            "/_livecell/x",
            &browser
        ));
        assert!(!is_browser_navigation(&Method::GET, "/healthz", &browser));
        assert!(!is_browser_navigation(
            &Method::GET,
            "/dashboard",
            &accept("application/json")
        ));
        assert!(!is_browser_navigation(
            &Method::GET,
            "/dashboard",
            &accept("*/*")
        ));
    }

    #[test]
    fn render_html_includes_refresh_for_transient_and_root() {
        let html_503 =
            render::render_html(StatusCode::SERVICE_UNAVAILABLE, None, "/", Some("req-1"));
        assert!(html_503.contains("503"));
        assert!(html_503.contains("Refresh page"));
        assert!(html_503.contains("req-1"));
        let html_404 = render::render_html(StatusCode::NOT_FOUND, None, "/missing", None);
        assert!(html_404.contains("404"));
        assert!(html_404.contains("Back to home"));
    }
}
