//! `/openapi.json` 与可选的 API 参考页。参考页从 jsDelivr 加载 Scalar，初始化写在同源脚本里，
//! 页面自带的 CSP 因此不需要 `'unsafe-inline'` 脚本；SecurityPlugin 只给没有 CSP 的响应补默认值。

use crate::OpenApiConfig;
use axum::body::Bytes;
use axum::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::routing::get;
use axum::Router;

const SCALAR: &str = "https://cdn.jsdelivr.net/npm/@scalar/api-reference";
const PAGE_POLICY: &str = "default-src 'self'; script-src 'self' https://cdn.jsdelivr.net; style-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net https://fonts.scalar.com; font-src 'self' data: https://fonts.scalar.com; img-src 'self' data: https:; connect-src 'self'; frame-ancestors 'none'";

pub(crate) fn init_script_path(docs: &str) -> String {
    format!("{docs}/init.js")
}

/// 文档在 start 时序列化一次，之后每次请求返回同一份字节。
pub(crate) fn router(config: &OpenApiConfig, document: Bytes) -> Router {
    let json = move || {
        let body = document.clone();
        async move { ([(CONTENT_TYPE, "application/json")], body) }
    };
    let router = Router::new().route(&config.path, get(json));
    let Some(docs) = &config.docs_path else {
        return router;
    };
    let script = init_script_path(docs);
    let html = page(&script);
    let init = format!(
        "Scalar.createApiReference('#app', {{ url: {} }})\n",
        serde_json::Value::from(config.path.as_str())
    );
    router
        .route(
            docs,
            get(move || {
                let html = html.clone();
                async move {
                    let headers = [
                        (CONTENT_TYPE, "text/html; charset=utf-8"),
                        (CONTENT_SECURITY_POLICY, PAGE_POLICY),
                        (CACHE_CONTROL, "no-cache"),
                    ];
                    (headers, html)
                }
            }),
        )
        .route(
            &script,
            get(move || {
                let init = init.clone();
                async move { ([(CONTENT_TYPE, "text/javascript; charset=utf-8")], init) }
            }),
        )
}

fn page(script: &str) -> String {
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>API Reference</title>\n</head>\n<body>\n<div id=\"app\"></div>\n<script src=\"{SCALAR}\"></script>\n<script src=\"{script}\"></script>\n</body>\n</html>\n"
    )
}
