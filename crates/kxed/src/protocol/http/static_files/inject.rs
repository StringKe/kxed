use kxed_core::http::Request;
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed_web_site::{PageHead, escape_json_ld_raw};
use std::future::Future;
use std::sync::Arc;

/// SPA HTML 模板中的 `<head>` 注入占位符。
pub const SPA_HEAD_PLACEHOLDER: &str = "<!--kxed:head-->";

/// SPA HTML 模板中的初始状态脚本占位符。
pub const SPA_STATE_PLACEHOLDER: &str = "<!--kxed:state-->";

/// 单次 SPA 请求解析出的 `<head>` 元信息与首屏初始 JSON 状态。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpaInjection {
    pub head: Option<PageHead>,
    pub initial_state: Option<serde_json::Value>,
}

impl SpaInjection {
    pub fn head(head: PageHead) -> Self {
        Self {
            head: Some(head),
            initial_state: None,
        }
    }

    pub fn with_state(mut self, state: serde_json::Value) -> Self {
        self.initial_state = Some(state);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.head.is_none() && self.initial_state.is_none()
    }
}

impl From<PageHead> for SpaInjection {
    fn from(head: PageHead) -> Self {
        Self::head(head)
    }
}

type SpaResolver = dyn Fn(&Request) -> Option<SpaInjection> + Send + Sync;

/// 按请求为 CSR SPA 模板注入首屏 `<head>` 与初始 JSON 状态的钩子，可作为 `App::plugin` 或 Axum `Layer` 挂载。
#[derive(Clone)]
pub struct SpaHeadInjector {
    resolver: Arc<SpaResolver>,
}

impl SpaHeadInjector {
    /// 注册仅返回 `Option<PageHead>` 的请求级解析钩子。
    pub fn new<F>(resolver: F) -> Self
    where
        F: Fn(&Request) -> Option<PageHead> + Send + Sync + 'static,
    {
        Self {
            resolver: Arc::new(move |req| resolver(req).map(SpaInjection::head)),
        }
    }

    /// 注册同时返回 `PageHead` 与初始 JSON 状态的请求级解析钩子。
    pub fn with_state<F>(resolver: F) -> Self
    where
        F: Fn(&Request) -> Option<SpaInjection> + Send + Sync + 'static,
    {
        Self {
            resolver: Arc::new(resolver),
        }
    }

    pub fn resolve(&self, request: &Request) -> Option<SpaInjection> {
        (self.resolver)(request)
    }

    /// 转为可直接挂在 `Router::layer` 上的原生中间件。
    pub fn layer(self) -> SpaHeadInjectorLayer {
        SpaHeadInjectorLayer(self)
    }
}

#[derive(Clone)]
pub struct SpaHeadInjectorLayer(SpaHeadInjector);

impl Middleware for SpaHeadInjectorLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let injector = self.0.clone();
        BoxHttpService::from_fn(move |mut req: Request| {
            let injector = injector.clone();
            let next = next.clone();
            async move {
                req.extensions_mut().insert(injector);
                next.call(req).await
            }
        })
    }
}

impl Plugin for SpaHeadInjector {
    fn start(&mut self, ctx: PluginRun) -> impl Future<Output = PluginResult> + Send {
        let injector = self.clone();
        async move {
            ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
                graphs.map_main(|router| router.layer(injector.layer()))
            })
        }
    }
}

/// 将 `PageHead` 与初始 JSON 状态安全注入 SPA HTML 模板；优先替换占位符，缺失时插入 `</head>` 之前。
pub fn inject_spa_html(
    html: &str,
    head: Option<&PageHead>,
    initial_state: Option<&serde_json::Value>,
) -> String {
    let head_markup = head.map(PageHead::render_html).unwrap_or_default();
    let state_markup = initial_state.map(render_state_script).unwrap_or_default();

    let after_head = if let Some(pos) = html.find(SPA_HEAD_PLACEHOLDER) {
        replace_range(html, pos, SPA_HEAD_PLACEHOLDER.len(), &head_markup)
    } else if !head_markup.is_empty() {
        insert_before_closing_head(html, &head_markup, true)
    } else {
        html.to_owned()
    };

    if let Some(pos) = after_head.find(SPA_STATE_PLACEHOLDER) {
        replace_range(&after_head, pos, SPA_STATE_PLACEHOLDER.len(), &state_markup)
    } else if !state_markup.is_empty() {
        insert_before_closing_head(&after_head, &state_markup, false)
    } else {
        after_head
    }
}

fn render_state_script(state: &serde_json::Value) -> String {
    let raw = serde_json::to_string(state).unwrap_or_else(|_| "null".to_owned());
    let safe = escape_json_ld_raw(&raw);
    format!("<script id=\"__KXED_STATE__\" type=\"application/json\">{safe}</script>")
}

fn replace_range(source: &str, start: usize, len: usize, replacement: &str) -> String {
    let mut out = String::with_capacity(source.len() - len + replacement.len());
    out.push_str(&source[..start]);
    out.push_str(replacement);
    out.push_str(&source[start + len..]);
    out
}

fn insert_before_closing_head(source: &str, snippet: &str, prepend_on_miss: bool) -> String {
    if let Some(pos) = find_closing_head(source) {
        let mut out = String::with_capacity(source.len() + snippet.len());
        out.push_str(&source[..pos]);
        out.push_str(snippet);
        out.push_str(&source[pos..]);
        out
    } else if prepend_on_miss {
        format!("{snippet}{source}")
    } else {
        format!("{source}{snippet}")
    }
}

fn find_closing_head(html: &str) -> Option<usize> {
    let bytes = html.as_bytes();
    const NEEDLE: &[u8] = b"</head>";
    bytes
        .windows(NEEDLE.len())
        .position(|window| window.eq_ignore_ascii_case(NEEDLE))
}

#[cfg(feature = "static-files")]
pub(super) async fn serve_injected_html(
    file_path: &std::path::Path,
    method: &kxed_core::http::Method,
    request_headers: &kxed_core::http::HeaderMap,
    injection: &SpaInjection,
    csp: &kxed_core::http::HeaderValue,
    vary_accept: bool,
) -> kxed_core::http::Response {
    use super::spa_etag::{append_vary_accept, matches_if_none_match};
    use crate::protocol::http::seo::weak_blake3_etag_bytes;
    use kxed_core::http::header::{
        CACHE_CONTROL, CONTENT_LENGTH, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG,
    };
    use kxed_core::http::response::IntoResponse;
    use kxed_core::http::{Body, HeaderValue, Method, StatusCode};

    let Ok(template) = tokio::fs::read_to_string(file_path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let rendered = inject_spa_html(
        &template,
        injection.head.as_ref(),
        injection.initial_state.as_ref(),
    );
    let etag = weak_blake3_etag_bytes(rendered.as_bytes());
    if matches_if_none_match(request_headers, &etag) {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        let headers = response.headers_mut();
        headers.insert(ETAG, etag);
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        headers.insert(CONTENT_SECURITY_POLICY, csp.clone());
        if vary_accept {
            append_vary_accept(headers);
        }
        return response;
    }
    let len = rendered.len();
    let body = if *method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(rendered)
    };
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(CONTENT_LENGTH, HeaderValue::from(len));
    headers.insert(ETAG, etag);
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(CONTENT_SECURITY_POLICY, csp.clone());
    if vary_accept {
        append_vary_accept(headers);
    }
    response
}

#[cfg(feature = "static-files")]
pub(super) fn is_html_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}
