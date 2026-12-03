//! 自包含默认错误页 HTML 渲染：零外部请求、明暗主题自适应、针对暂态错误与根路径提供原生刷新入口。

use axum::http::StatusCode;

pub(super) fn render_html(
    status: StatusCode,
    code: Option<&str>,
    retry_path: &str,
    request_id: Option<&str>,
) -> String {
    let (title, detail, transient) = copy_for(status, code);
    let status_num = status.as_u16();
    let mut actions = String::new();
    let is_root = retry_path == "/";
    if transient || is_root {
        let href = escape_html(retry_path);
        actions.push_str(&format!(
            "<a class=\"kxed-err-btn kxed-err-primary\" href=\"{href}\">Refresh page</a>"
        ));
    }
    if !is_root {
        let primary = if transient { "" } else { " kxed-err-primary" };
        actions.push_str(&format!(
            "<a class=\"kxed-err-btn{primary}\" href=\"/\">Back to home</a>"
        ));
    }
    let footer = request_id
        .map(|id| {
            format!(
                "<p class=\"kxed-err-meta\">Request ID: <code>{}</code></p>",
                escape_html(id)
            )
        })
        .unwrap_or_default();
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{status_num} {title}</title><style>{STYLE}</style></head>\
<body><main class=\"kxed-err\" role=\"alert\">\
<span class=\"kxed-err-code\">{status_num}</span>\
<h1>{title}</h1><p class=\"kxed-err-detail\">{detail}</p>\
<div class=\"kxed-err-actions\">{actions}</div>{footer}\
</main></body></html>"
    )
}

fn copy_for(status: StatusCode, code: Option<&str>) -> (&'static str, &'static str, bool) {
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

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

const STYLE: &str = "\
:root{color-scheme:light dark}\
*{box-sizing:border-box}\
body{margin:0;min-height:100vh;min-height:100dvh;display:grid;place-items:center;\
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
.kxed-err-primary{background:#228be6;border-color:#228be6;color:#fff}\
.kxed-err-meta{margin:1.25rem 0 0;font-size:0.75rem;color:#868e96}\
@media(prefers-color-scheme:dark){\
body{background:#141517;color:#e9ecef}\
.kxed-err{background:#1a1b1e;border-color:#373a40;box-shadow:none}\
.kxed-err-code{background:rgba(255,107,107,.18);color:#ff8787}\
.kxed-err-detail{color:#adb5bd}\
.kxed-err-btn{border-color:#495057}\
.kxed-err-primary{background:#339af0;border-color:#339af0;color:#0b1320}}";
