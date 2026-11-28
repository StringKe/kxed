//! `/openapi.json` 与可选的 API 参考页。参考页的 Scalar 是仓库内 vendor 的构建，与初始化脚本都同源提供，页面 CSP 因此只放行 `script-src 'self'`；SecurityPlugin 只给没有 CSP 的响应补默认值。

use crate::openapi::OpenApiConfig;
use axum::body::Bytes;
use axum::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::routing::get;
use axum::Router;

/// 与 `assets/vendor/README.md` 记录的版本一致，写进脚本地址的查询串，升级后浏览器缓存随之失效。
const SCALAR_VERSION: &str = "1.74.0";
const SCALAR: &[u8] = include_bytes!("../../assets/openapi/vendor/scalar-api-reference.js");
const PAGE_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' data: https:; connect-src 'self'; frame-ancestors 'none'";
const JAVASCRIPT: &str = "text/javascript; charset=utf-8";

pub(crate) fn init_script_path(docs: &str) -> String {
    format!("{docs}/init.js")
}

pub(crate) fn scalar_script_path(docs: &str) -> String {
    format!("{docs}/scalar.js")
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
    let scalar = scalar_script_path(docs);
    let html = page(&scalar, &script);
    // 默认字体与遥测都连 scalar.com，页面 CSP 不放行外部来源，这里关掉，参考页在内网部署同样完整。
    let init = format!(
        "Scalar.createApiReference('#app', {{ url: {}, withDefaultFonts: false, telemetry: false }})\n",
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
                async move { ([(CONTENT_TYPE, JAVASCRIPT)], init) }
            }),
        )
        .route(
            &scalar,
            get(|| async {
                let headers = [
                    (CONTENT_TYPE, JAVASCRIPT),
                    (CACHE_CONTROL, "public, max-age=31536000, immutable"),
                ];
                (headers, Bytes::from_static(SCALAR))
            }),
        )
}

fn page(scalar: &str, script: &str) -> String {
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>API Reference</title>\n</head>\n<body>\n<div id=\"app\"></div>\n<script src=\"{scalar}?v={SCALAR_VERSION}\"></script>\n<script src=\"{script}\"></script>\n</body>\n</html>\n"
    )
}
