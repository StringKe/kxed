//! 自包含默认错误页 HTML 渲染：零外部请求、明暗主题自适应、针对暂态错误与根路径提供原生刷新入口。

use kxed_core::http::StatusCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorLang {
    En,
    ZhCn,
}

impl ErrorLang {
    const fn html_lang(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    const fn refresh_label(self) -> &'static str {
        match self {
            Self::En => "Refresh page",
            Self::ZhCn => "刷新页面",
        }
    }

    const fn home_label(self) -> &'static str {
        match self {
            Self::En => "Back to home",
            Self::ZhCn => "返回首页",
        }
    }

    const fn request_id_prefix(self) -> &'static str {
        match self {
            Self::En => "Request ID: ",
            Self::ZhCn => "请求编号：",
        }
    }
}

pub(super) fn render_html(
    status: StatusCode,
    code: Option<&str>,
    retry_path: &str,
    request_id: Option<&str>,
    lang: ErrorLang,
) -> String {
    let (title, detail, transient) = copy_for(status, code, lang);
    let status_num = status.as_u16();
    let mut actions = String::new();
    let is_root = retry_path == "/";
    if transient || is_root {
        let href = escape_html(retry_path);
        let refresh = lang.refresh_label();
        actions.push_str(&format!(
            "<a class=\"kxed-err-btn kxed-err-primary\" href=\"{href}\">{refresh}</a>"
        ));
    }
    if !is_root {
        let primary = if transient { "" } else { " kxed-err-primary" };
        let home = lang.home_label();
        actions.push_str(&format!(
            "<a class=\"kxed-err-btn{primary}\" href=\"/\">{home}</a>"
        ));
    }
    let footer = request_id
        .map(|id| {
            format!(
                "<p class=\"kxed-err-meta\">{}<code>{}</code></p>",
                lang.request_id_prefix(),
                escape_html(id)
            )
        })
        .unwrap_or_default();
    let html_lang = lang.html_lang();
    format!(
        "<!doctype html><html lang=\"{html_lang}\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{status_num} {title}</title><style>{STYLE}</style></head>\
<body><main class=\"kxed-err\" role=\"alert\">\
<span class=\"kxed-err-code\">{status_num}</span>\
<h1>{title}</h1><p class=\"kxed-err-detail\">{detail}</p>\
<div class=\"kxed-err-actions\">{actions}</div>{footer}\
</main></body></html>"
    )
}

fn copy_for(
    status: StatusCode,
    code: Option<&str>,
    lang: ErrorLang,
) -> (&'static str, &'static str, bool) {
    match lang {
        ErrorLang::En => copy_for_en(status, code),
        ErrorLang::ZhCn => copy_for_zh_cn(status, code),
    }
}

fn copy_for_en(status: StatusCode, code: Option<&str>) -> (&'static str, &'static str, bool) {
    if code == Some("maintenance") {
        return (
            "Service under maintenance",
            "The service is temporarily down for maintenance. Please refresh in a moment.",
            true,
        );
    }
    match status {
        StatusCode::BAD_REQUEST => (
            "Bad request",
            "The request could not be understood by the server.",
            false,
        ),
        StatusCode::UNAUTHORIZED => (
            "Sign in required",
            "Authentication is required to access this page.",
            false,
        ),
        StatusCode::FORBIDDEN => (
            "Access denied",
            "You do not have permission to open this page.",
            false,
        ),
        StatusCode::NOT_FOUND => (
            "Page not found",
            "The link may be out of date, or the address was mistyped.",
            false,
        ),
        StatusCode::REQUEST_TIMEOUT => (
            "Request timed out",
            "The server timed out waiting for the request. Refresh to try again.",
            true,
        ),
        StatusCode::PAYLOAD_TOO_LARGE => (
            "Payload too large",
            "The request payload exceeds the allowed size limit.",
            false,
        ),
        StatusCode::TOO_MANY_REQUESTS => (
            "Too many requests",
            "You have sent too many requests in a short time. Wait a moment and refresh.",
            true,
        ),
        StatusCode::BAD_GATEWAY => (
            "Bad gateway",
            "An upstream service returned an invalid response. Refresh to try again.",
            true,
        ),
        StatusCode::SERVICE_UNAVAILABLE => (
            "Service temporarily unavailable",
            "The service is temporarily busy. Refresh the page in a moment.",
            true,
        ),
        StatusCode::GATEWAY_TIMEOUT => (
            "Gateway timed out",
            "The request took too long to complete. Refresh to try again.",
            true,
        ),
        s if s.is_server_error() => (
            "Something went wrong",
            "An unexpected error occurred while opening this page. Refresh to try again.",
            true,
        ),
        _ => (
            "Request could not be completed",
            "The page could not be displayed for this request.",
            false,
        ),
    }
}

fn copy_for_zh_cn(status: StatusCode, code: Option<&str>) -> (&'static str, &'static str, bool) {
    if code == Some("maintenance") {
        return ("服务维护中", "服务正在维护，请稍后刷新重试。", true);
    }
    match status {
        StatusCode::BAD_REQUEST => ("请求无效", "服务器无法理解当前请求。", false),
        StatusCode::UNAUTHORIZED => ("需要登录", "请先登录后再访问此页面。", false),
        StatusCode::FORBIDDEN => ("无权访问", "你没有打开此页面的权限。", false),
        StatusCode::NOT_FOUND => ("页面不存在", "链接可能已经失效，或者地址输入有误。", false),
        StatusCode::REQUEST_TIMEOUT => ("请求超时", "服务器等待请求超时，请刷新后重试。", true),
        StatusCode::PAYLOAD_TOO_LARGE => {
            ("请求内容过大", "提交的数据超过了允许的大小限制。", false)
        }
        StatusCode::TOO_MANY_REQUESTS => (
            "请求过于频繁",
            "短时间内发送了过多请求，请稍后再刷新。",
            true,
        ),
        StatusCode::BAD_GATEWAY => (
            "网关响应异常",
            "上游服务返回了无效响应，请刷新后重试。",
            true,
        ),
        StatusCode::SERVICE_UNAVAILABLE => ("服务暂不可用", "服务繁忙，请稍后刷新页面。", true),
        StatusCode::GATEWAY_TIMEOUT => ("网关超时", "请求处理时间过长，请刷新后重试。", true),
        s if s.is_server_error() => ("页面无法打开", "打开页面时出错，请刷新后重试。", true),
        _ => ("无法完成请求", "当前请求无法显示页面。", false),
    }
}

fn escape_html(input: &str) -> std::borrow::Cow<'_, str> {
    kxed_utils::text::escape_html(input)
}

const STYLE: &str = "\
:root{color-scheme:light dark}\
*{box-sizing:border-box}\
body{margin:0;min-height:100vh;min-height:100dvh;display:grid;place-items:center;align-content:center;\
padding:1.5rem;font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;\
background:#f8f9fa;color:#212529}\
.kxed-err{width:min(28rem,100%);padding:2rem 1.75rem;border-radius:0.75rem;\
border:1px solid #dee2e6;background:#fff;text-align:center;\
box-shadow:0 1px 3px rgba(0,0,0,.06)}\
.kxed-err-code{display:inline-block;padding:0.125rem 0.75rem;border-radius:999px;\
font-size:0.875rem;font-weight:600;font-variant-numeric:tabular-nums;\
background:rgba(224,49,49,.12);color:#c92a2a}\
h1{margin:0.875rem 0 0;font-size:1.375rem;line-height:1.3}\
.kxed-err-detail{margin:0.5rem 0 0;color:#495057;font-size:0.9375rem;line-height:1.5}\
.kxed-err-actions{margin-top:1.5rem;display:flex;flex-wrap:wrap;gap:0.5rem;justify-content:center}\
.kxed-err-btn{display:inline-flex;align-items:center;justify-content:center;\
min-height:2.25rem;padding:0 1rem;border-radius:0.375rem;border:1px solid #ced4da;\
text-decoration:none;font-size:0.875rem;font-weight:500;color:inherit;background:transparent}\
.kxed-err-primary{background:var(--kxed-primary,#2563eb);border-color:var(--kxed-primary,#2563eb);color:#fff}\
.kxed-err-btn:not(.kxed-err-primary):hover{background:rgba(0,0,0,.05)}\
.kxed-err-primary:hover{background:var(--kxed-primary,#2563eb);filter:brightness(.92)}\
.kxed-err-btn:focus-visible{outline:2px solid var(--kxed-primary,#2563eb);outline-offset:2px}\
.kxed-err-meta{margin:1.25rem 0 0;font-size:0.75rem;color:#868e96}\
.kxed-err-meta code{overflow-wrap:anywhere;user-select:all}\
@media(prefers-color-scheme:dark){\
body{background:#141517;color:#e9ecef}\
.kxed-err{background:#1a1b1e;border-color:#373a40;box-shadow:none}\
.kxed-err-code{background:rgba(255,107,107,.18);color:#ff8787}\
.kxed-err-detail{color:#adb5bd}\
.kxed-err-btn{border-color:#495057}\
.kxed-err-btn:not(.kxed-err-primary):hover{background:rgba(255,255,255,.06)}\
.kxed-err-primary{background:var(--kxed-primary,#2563eb);border-color:var(--kxed-primary,#2563eb);color:#fff}}";
