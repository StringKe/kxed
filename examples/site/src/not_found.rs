//! 站内所有「找不到」都用站点自己的版式，状态码仍是 404、带 `X-Robots-Tag: noindex`：
//! 未知路径落进 [`CATCH_ALL`] 页面；不存在的文档或示例由 Livecell 先回 404，在 `ErrorPages` 阶段改成渲染同一个页面。

use crate::busy::{soften, Links};
use kxed::axum::body::Body;
use kxed::axum::extract::{MatchedPath, OriginalUri, Request};
use kxed::axum::http::header::{CONTENT_LENGTH, IF_MODIFIED_SINCE, IF_NONE_MATCH, RANGE};
use kxed::axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use kxed::axum::middleware::{from_fn, from_fn_with_state, Next};
use kxed::axum::response::{IntoResponse, Response};
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use std::sync::Arc;

/// 兜底路由：没有别的路由认领的路径都落到「找不到」页面。
pub const CATCH_ALL: &str = "/{*rest}";
/// 重新请求页面时用的地址，由 [`CATCH_ALL`] 接住。
const PAGE: &str = "/_site/not-found";

/// 站点的错误页：找不到换成站内版式的 404 页，限流与容量用尽换成「稍后重试」页，页里带顶栏的栏目链接。
pub struct ErrorPagesPlugin(pub Links);

impl Plugin for ErrorPagesPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let links = Arc::clone(&self.0);
        ctx.http_transform(HttpStage::ErrorPages, move |graphs| {
            graphs.map_main(move |router| {
                router
                    .layer(from_fn(replace))
                    .layer(from_fn_with_state(links, soften))
            })
        })
    }
}

async fn replace(request: Request, next: Next) -> Response {
    let wants_page = request.method() == Method::GET;
    let catch_all = request
        .extensions()
        .get::<MatchedPath>()
        .is_some_and(|matched| matched.as_str() == CATCH_ALL);
    if catch_all {
        // 浏览器、curl 与探针发的 Accept 各不相同，GET 一律给页面，状态码仍是 404；其他方法只要状态码。
        return if wants_page {
            missing(next.run(request).await)
        } else {
            StatusCode::NOT_FOUND.into_response()
        };
    }
    let headers = request.headers().clone();
    let extensions = request.extensions().clone();
    let retry = next.clone();
    let response = next.run(request).await;
    if !wants_page || response.status() != StatusCode::NOT_FOUND {
        return response;
    }
    let Some(mut page) = page_request(headers) else {
        return response;
    };
    *page.extensions_mut() = extensions;
    page.extensions_mut()
        .insert(OriginalUri(Uri::from_static(PAGE)));
    let replacement = retry.run(page).await;
    if replacement.status().is_success() {
        missing(replacement)
    } else {
        response
    }
}

/// 「找不到」页面的响应：页面本身渲染成功，状态码改回 404，搜索引擎不收录。
fn missing(mut page: Response) -> Response {
    if page.status().is_success() {
        *page.status_mut() = StatusCode::NOT_FOUND;
        page.headers_mut()
            .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    }
    page
}

/// 同一个访客（cookie、语言、`Accept`）对 [`PAGE`] 的请求；条件请求头去掉，免得拿到 304。
fn page_request(headers: HeaderMap) -> Option<Request> {
    let mut page = Request::builder()
        .method(Method::GET)
        .uri(PAGE)
        .body(Body::empty())
        .ok()?;
    *page.headers_mut() = headers;
    for name in [CONTENT_LENGTH, IF_NONE_MATCH, IF_MODIFIED_SINCE, RANGE] {
        page.headers_mut().remove(name);
    }
    Some(page)
}

#[cfg(test)]
mod tests {
    use super::{missing, page_request, PAGE};
    use kxed::axum::http::header::{COOKIE, IF_NONE_MATCH};
    use kxed::axum::http::{HeaderMap, HeaderValue, StatusCode};
    use kxed::axum::response::IntoResponse;

    #[test]
    fn the_replacement_request_keeps_the_visitor_but_not_the_conditions() {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, HeaderValue::from_static("a=b"));
        headers.insert(IF_NONE_MATCH, HeaderValue::from_static("\"x\""));
        let request = page_request(headers).expect("valid request");
        assert_eq!(request.uri().path(), PAGE);
        assert!(request.headers().contains_key(COOKIE));
        assert!(!request.headers().contains_key(IF_NONE_MATCH));
    }

    #[test]
    fn a_rendered_page_becomes_a_404_that_search_engines_skip() {
        let page = missing("<p>x</p>".into_response());
        assert_eq!(page.status(), StatusCode::NOT_FOUND);
        assert_eq!(page.headers()["x-robots-tag"], "noindex");
        let failed = missing(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
