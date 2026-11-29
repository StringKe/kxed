//! 限流或容量用尽时的浏览器友好错误页：对携带 `Accept: text/html` 的 GET/HEAD 请求返回自带内联样式的静态「稍后重试」页（当前正缺容量，不进入 Livecell 渲染）；
//! 状态码与 `Retry-After` 保持不变，非 HTML 客户端仍收到 JSON 错误体。

use crate::library::{escape, Library};
use kxed::axum::body::Body;
use kxed::axum::extract::{Request, State};
use kxed::axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER};
use kxed::axum::http::{HeaderValue, Method, StatusCode};
use kxed::axum::middleware::Next;
use kxed::axum::response::Response;
use kxed::http::accepts_html;
use std::sync::Arc;

/// 自动重新加载的间隔下限：服务端只要求等 1 秒，浏览器每秒重试一次反而加重拥堵。
const MIN_RELOAD_SECONDS: u64 = 3;
const MAX_RELOAD_SECONDS: u64 = 30;

const STYLE: &str = "\
:root{color-scheme:light dark;--bg:light-dark(#fff,#242424);--surface:light-dark(#f8f9fa,#2e2e2e);--fg:light-dark(#212529,#fff);--muted:light-dark(#495057,#b8b8b8);--line:light-dark(#dee2e6,#424242);--primary:light-dark(#1971c2,#74c0fc);--button:#1971c2;--button-hover:#1864ab}\
*{box-sizing:border-box}\
body{margin:0;min-height:100vh;display:flex;flex-direction:column;background:var(--bg);color:var(--fg);font:16px/1.65 -apple-system,BlinkMacSystemFont,'Segoe UI','PingFang SC','Noto Sans SC',sans-serif}\
header{display:flex;align-items:center;height:60px;padding:0 max(24px,calc((100% - 1400px)/2));border-bottom:1px solid var(--line)}\
header img{height:26px;width:auto}\
header nav{display:flex;gap:20px;margin-left:36px}\
header nav a{color:var(--muted);font-size:14px;font-weight:500;text-decoration:none}\
header nav a:hover{color:var(--fg)}\
.dark{display:none}\
@media (prefers-color-scheme:dark){.light{display:none}.dark{display:inline}}\
@media (max-width:640px){header nav{display:none}}\
main{flex:1;display:grid;align-content:center;justify-items:start;gap:16px;width:100%;max-width:44rem;margin:0 auto;padding:64px 24px}\
.card{width:100%;display:grid;justify-items:start;gap:16px;padding:32px;border:1px solid var(--line);border-radius:12px;background:var(--surface)}\
.status{display:inline-flex;align-items:center;margin:0;padding:4px 12px;border:1px solid var(--line);border-radius:999px;color:var(--primary);font:700 14px/1.4 ui-monospace,SFMono-Regular,Menlo,monospace}\
h1{margin:0;font-size:28px;line-height:1.25;letter-spacing:-.015em}\
p{margin:0;color:var(--muted)}\
.actions{display:flex;flex-wrap:wrap;gap:12px;margin-top:8px}\
.button{display:inline-flex;align-items:center;height:38px;padding:0 18px;border:1px solid var(--line);border-radius:8px;background:var(--bg);color:var(--fg);font-size:14px;font-weight:500;text-decoration:none}\
.button:hover{border-color:var(--primary)}\
.primary{border-color:var(--button);background:var(--button);color:#fff}\
.primary:hover{border-color:var(--button-hover);background:var(--button-hover)}\
footer{padding:20px max(24px,calc((100% - 1400px)/2));border-top:1px solid var(--line);color:var(--muted);font-size:13px}";

/// 页面顶栏的栏目链接：名字与地址。
pub type Links = Arc<Vec<(String, String)>>;

/// 与顶栏相同的栏目：每个大区的落地页，再加示例。
pub fn links(library: &Library) -> Links {
    let sections = library
        .sections()
        .iter()
        .map(|section| (section.title.clone(), section.landing.clone()));
    let examples = ("示例".to_owned(), "/examples".to_owned());
    Arc::new(sections.chain([examples]).collect())
}

/// `ErrorPages` 阶段的中间件，由 [`crate::not_found::ErrorPagesPlugin`] 挂上：一个阶段只能有一个插件注册。
pub async fn soften(State(links): State<Links>, request: Request, next: Next) -> Response {
    let wants_page =
        matches!(*request.method(), Method::GET | Method::HEAD) && accepts_html(request.headers());
    let response = next.run(request).await;
    if wants_page && is_busy(&response) {
        return page(&response, &links);
    }
    response
}

/// 限流（429）或容量用尽（503）且正文是 JSON：Livecell 的准入拒绝与转发失败；它自己渲染的 HTML 结果页不动。
fn is_busy(response: &Response) -> bool {
    let busy = matches!(
        response.status(),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
    );
    let json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    busy && json
}

fn page(busy: &Response, links: &[(String, String)]) -> Response {
    let retry = busy.headers().get(RETRY_AFTER).cloned();
    let seconds = retry
        .as_ref()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0)
        .clamp(MIN_RELOAD_SECONDS, MAX_RELOAD_SECONDS);
    let mut response = Response::new(Body::from(document(busy.status(), seconds, links)));
    *response.status_mut() = busy.status();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    headers.insert(
        RETRY_AFTER,
        retry.unwrap_or_else(|| HeaderValue::from(seconds)),
    );
    response
}

fn document(status: StatusCode, seconds: u64, links: &[(String, String)]) -> String {
    let (heading, reason) = if status == StatusCode::TOO_MANY_REQUESTS {
        (
            "访问太频繁，请稍后重试",
            "短时间内来自你的网络的请求太多了。",
        )
    } else {
        ("服务暂时繁忙，请稍后重试", "现在同时访问的人太多了。")
    };
    let nav: String = links
        .iter()
        .map(|(title, route)| format!("<a href=\"{}\">{}</a>", escape(route), escape(title)))
        .collect();
    format!(
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<meta name=\"robots\" content=\"noindex\"><meta http-equiv=\"refresh\" content=\"{seconds}\">\
<title>稍后重试 - kxed</title><link rel=\"icon\" href=\"/favicon.svg\" type=\"image/svg+xml\">\
<style>{STYLE}</style></head><body>\
<header><a href=\"/\" aria-label=\"kxed 首页\">\
<img class=\"light\" src=\"/brand/logo-horizontal-light.svg\" alt=\"kxed\" width=\"114\" height=\"32\">\
<img class=\"dark\" src=\"/brand/logo-horizontal-dark.svg\" alt=\"\" width=\"114\" height=\"32\"></a>\
<nav aria-label=\"站点栏目\">{nav}</nav></header>\
<main><div class=\"card\"><p class=\"status\">HTTP {code}</p><h1>{heading}</h1>\
<p>{reason}等几秒再打开页面，这一页会在 {seconds} 秒后自动重新加载。</p>\
<div class=\"actions\"><a class=\"button primary\" href=\"\">现在重试</a>\
<a class=\"button\" href=\"/docs\">浏览文档</a></div></div></main>\
<footer>一份代码，一个 binary，一个或多个实例。</footer></body></html>",
        code = status.as_u16()
    )
}

#[cfg(test)]
mod tests {
    use super::{is_busy, page};
    use kxed::axum::body::to_bytes;
    use kxed::axum::http::header::{CONTENT_TYPE, RETRY_AFTER};
    use kxed::axum::http::StatusCode;
    use kxed::axum::response::{IntoResponse, Response};

    fn json(status: StatusCode, retry: &str) -> Response {
        (
            status,
            [
                (CONTENT_TYPE, "application/json; charset=utf-8"),
                (RETRY_AFTER, retry),
            ],
            r#"{"error":"Livecell forward is temporarily unavailable"}"#,
        )
            .into_response()
    }

    #[kxed::tokio::test]
    async fn a_json_rejection_becomes_a_chinese_page_that_keeps_status_and_retry_after() {
        let rejected = json(StatusCode::TOO_MANY_REQUESTS, "1");
        assert!(is_busy(&rejected));
        let nav = [("教程".to_owned(), "/docs/guide".to_owned())];
        let shown = page(&rejected, &nav);
        assert_eq!(shown.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(shown.headers()[RETRY_AFTER], "1");
        assert!(shown.headers()[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html"));
        let body = to_bytes(shown.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("请稍后重试"), "{body}");
        assert!(
            body.contains("<a href=\"/docs/guide\">教程</a>"),
            "the page keeps the site's sections: {body}"
        );
        assert!(
            body.contains("3 秒后自动重新加载"),
            "the reload waits longer than the one second asked for"
        );
        assert!(
            !body.contains("Livecell"),
            "no internal names reach the reader"
        );
    }

    #[test]
    fn only_json_rejections_are_replaced() {
        let html = (
            StatusCode::SERVICE_UNAVAILABLE,
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            "<p>x</p>",
        )
            .into_response();
        assert!(!is_busy(&html), "Livecell's own result page is kept");
        assert!(!is_busy(&json(StatusCode::NOT_FOUND, "1")));
        assert!(is_busy(&json(StatusCode::SERVICE_UNAVAILABLE, "1")));
    }
}
