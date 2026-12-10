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
    let html = page(config, &scalar, &script);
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

fn page(config: &OpenApiConfig, scalar: &str, script: &str) -> String {
    let lang = config
        .lang
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("en");
    let raw_title = config.title.trim();
    let title = if raw_title.is_empty() || raw_title == "API" {
        "API Reference".to_owned()
    } else {
        format!("{raw_title} · API Reference")
    };
    let favicon = config
        .favicon
        .as_deref()
        .map(str::trim)
        .filter(|href| !href.is_empty())
        .map(|href| {
            let escaped = kxed_utils::text::escape_html_attr(href);
            if href.ends_with(".svg") {
                format!("<link rel=\"icon\" type=\"image/svg+xml\" href=\"{escaped}\">\n")
            } else {
                format!("<link rel=\"icon\" href=\"{escaped}\">\n")
            }
        })
        .unwrap_or_default();
    let escaped_lang = kxed_utils::text::escape_html_attr(lang);
    let escaped_title = kxed_utils::text::escape_html_text(&title);
    format!(
        "<!doctype html>\n<html lang=\"{escaped_lang}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{escaped_title}</title>\n{favicon}</head>\n<body>\n<div id=\"app\"></div>\n<script src=\"{scalar}?v={SCALAR_VERSION}\"></script>\n<script src=\"{script}\"></script>\n</body>\n</html>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_page_renders_title_lang_and_optional_favicon() {
        let mut config = OpenApiConfig {
            path: "/openapi.json".to_owned(),
            docs_path: Some("/docs".to_owned()),
            title: "Acme Billing".to_owned(),
            version: "1.0.0".to_owned(),
            lang: Some("zh-CN".to_owned()),
            favicon: Some("/brand/icon.svg".to_owned()),
        };
        let html = page(&config, "/docs/scalar.js", "/docs/init.js");
        assert!(html.contains("<html lang=\"zh-CN\">"), "{html}");
        assert!(
            html.contains("<title>Acme Billing · API Reference</title>"),
            "{html}"
        );
        assert!(
            html.contains("<link rel=\"icon\" type=\"image/svg+xml\" href=\"/brand/icon.svg\">"),
            "{html}"
        );

        config.title = "API".to_owned();
        config.lang = None;
        config.favicon = None;
        let fallback = page(&config, "/docs/scalar.js", "/docs/init.js");
        assert!(fallback.contains("<html lang=\"en\">"), "{fallback}");
        assert!(
            fallback.contains("<title>API Reference</title>"),
            "{fallback}"
        );
        assert!(!fallback.contains("rel=\"icon\""), "{fallback}");
    }
}
