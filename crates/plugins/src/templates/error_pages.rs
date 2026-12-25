use crate::templates::Templates;
use crate::templates::request_ctx::{
    RequestTemplateData, extract_request_data_sync, merge_kxed_context, with_render_runtime,
    with_request_data_sync,
};
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Request;
use kxed_core::http::middleware::Next;
use kxed_core::http::response::Response;
use kxed_core::request::{
    append_vary_accept, is_replaceable_error, prefers_html, replace_with_html_error,
};
use kxed_core::{AppCtx, RequestContext};
use kxed_web_site::SitePolicy;
use minijinja::ErrorKind;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// `TemplatesPlugin::with_error_pages` 的渲染器：浏览器请求的 4xx、5xx 换成 `<dir>/<status>.html`，没有时取 `<dir>/4xx.html` 或 `<dir>/5xx.html`。
/// 挂在 `HttpStage::ErrorPages`（`request_ctx` 中间件外侧），因此在请求进入前独立捕获路径与语言上下文，确保外层 4xx 错误页不丢语言、RTL 方向与 `t()`。
pub(crate) struct ErrorPages {
    default_dir: Option<String>,
    templates: Arc<Templates>,
    /// 每个状态码的缺模板或渲染失败只 warn 一次，扫描器打出的大量 404 不刷屏。
    warned: Mutex<HashSet<u16>>,
}

struct CapturedErrorRequest {
    request_id: Option<String>,
    app_ctx: Option<AppCtx>,
    request_data: Arc<RequestTemplateData>,
}

impl ErrorPages {
    pub(crate) fn new(default_dir: Option<&str>, templates: Arc<Templates>) -> Self {
        Self {
            default_dir: default_dir.map(|dir| dir.trim().trim_matches('/').to_owned()),
            templates,
            warned: Mutex::default(),
        }
    }

    pub(crate) async fn layer(pages: Arc<Self>, request: Request, next: Next) -> Response {
        let policy = SitePolicy::from_extensions(request.extensions()).cloned();
        let captured = prefers_html(request.headers()).then(|| CapturedErrorRequest {
            request_id: request
                .extensions()
                .get::<RequestContext>()
                .map(|context| context.request_id().to_owned()),
            app_ctx: AppCtx::from_extensions(request.extensions()).ok(),
            request_data: Arc::new(extract_request_data_sync(&request)),
        });
        let mut response = next.run(request).await;
        if !is_replaceable_error(&response) {
            return response;
        }
        let targets = pages.resolve_targets(policy.as_deref());
        if targets.is_empty() {
            return response;
        }
        // 同一个错误按 Accept 给出 HTML 或原响应，两种表示都要告诉缓存按 Accept 区分。
        append_vary_accept(&mut response);
        match captured {
            Some(captured) => pages.replace(response, captured, &targets),
            None => response,
        }
    }

    /// 模板只拿到状态码、`AppErr` 的 code、request id 与 `kxed` 请求路径/语言上下文，`AppErr` 的 message 不进页面。
    fn replace(
        &self,
        response: Response,
        captured: CapturedErrorRequest,
        targets: &[(Option<&str>, &str)],
    ) -> Response {
        replace_with_html_error(response, captured.request_id.as_deref(), false, |meta| {
            // 没有的值不放进上下文：未定义变量打印为空、`{% if code %}` 为假，null 会被打印成 `None`。
            let mut base = serde_json::Map::new();
            base.insert("status".to_owned(), meta.status.as_u16().into());
            if let Some(code) = meta.code {
                base.insert("code".to_owned(), code.into());
            }
            if let Some(request_id) = meta.request_id {
                base.insert("request_id".to_owned(), request_id.into());
            }
            let base = serde_json::Value::Object(base);
            let render_result = with_request_data_sync(Arc::clone(&captured.request_data), || {
                if let Some(app_ctx) = &captured.app_ctx {
                    let context =
                        merge_kxed_context(app_ctx, self.templates.context_extenders(), base)
                            .unwrap_or(serde_json::Value::Null);
                    with_render_runtime(app_ctx, || self.render(meta.status, &context, targets))
                } else {
                    let context = attach_minimal_kxed(base, &captured.request_data);
                    self.render(meta.status, &context, targets)
                }
            });
            match render_result {
                Ok(page) => Some(page),
                Err(reason) => {
                    self.warn_once(meta.status, &reason);
                    None
                }
            }
        })
    }

    /// 按优先级生成 `(站点命名空间, 错误页目录)` 候选列表：`None` 表示基础默认模板环境。
    fn resolve_targets<'a>(
        &'a self,
        policy: Option<&'a SitePolicy>,
    ) -> Vec<(Option<&'a str>, &'a str)> {
        let namespace = policy.and_then(|p| p.template.namespace.as_deref());
        let policy_dir = policy.and_then(|p| p.template.error_pages.as_deref());
        let site_dir = namespace.and_then(|ns| self.templates.site_error_pages(ns));
        let default_dir = self.default_dir.as_deref();

        let mut targets = Vec::new();
        let mut push = |ns: Option<&'a str>, dir: &'a str| {
            if !targets.contains(&(ns, dir)) {
                targets.push((ns, dir));
            }
        };

        if let Some(dir) = policy_dir {
            push(namespace, dir);
            if namespace.is_some() {
                push(None, dir);
            }
        }
        if let (Some(ns), Some(dir)) = (namespace, site_dir) {
            push(Some(ns), dir);
        }
        if let (Some(ns), Some(dir)) = (namespace, default_dir) {
            push(Some(ns), dir);
        }
        if let Some(dir) = default_dir {
            push(None, dir);
        }
        targets
    }

    fn render(
        &self,
        status: StatusCode,
        context: &serde_json::Value,
        targets: &[(Option<&str>, &str)],
    ) -> Result<String, String> {
        let class = if status.is_server_error() {
            "5xx"
        } else {
            "4xx"
        };
        let mut tried = Vec::new();
        for &(namespace, dir) in targets {
            let names = [status.as_str(), class].map(|stem| match dir {
                "" => format!("{stem}.html"),
                prefix => format!("{prefix}/{stem}.html"),
            });
            for name in &names {
                let started = kxed_core::debug_trace::is_recording().then(Instant::now);
                let rendered = match namespace {
                    Some(ns) => self.templates.render_body_for_site(Some(ns), name, context),
                    None => self.templates.render_body_base(name, context),
                };
                match rendered {
                    Ok(page) => {
                        if let Some(started) = started {
                            crate::templates::trace::record_render(
                                "error_page",
                                name,
                                namespace,
                                page.len(),
                                true,
                                started,
                            );
                        }
                        return Ok(page);
                    }
                    Err(error) if error.kind() == ErrorKind::TemplateNotFound => {
                        tried.push(name.clone());
                    }
                    Err(error) => {
                        if let Some(started) = started {
                            crate::templates::trace::record_render(
                                "error_page",
                                name,
                                namespace,
                                0,
                                false,
                                started,
                            );
                        }
                        return Err(format!("template {name:?}: {error:#}"));
                    }
                }
            }
        }
        Err(format!("no error page template found in {tried:?}"))
    }

    fn warn_once(&self, status: StatusCode, reason: &str) {
        let first = self
            .warned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(status.as_u16());
        if first {
            tracing::warn!(
                status = status.as_u16(),
                error = reason,
                "templates: the error page could not be rendered, so the original response is sent; later failures for this status are not logged"
            );
        }
    }
}

fn attach_minimal_kxed(
    mut value: serde_json::Value,
    request: &RequestTemplateData,
) -> serde_json::Value {
    let mut kxed = serde_json::Map::new();
    if let Some(path) = &request.path {
        kxed.insert("path".to_owned(), serde_json::Value::String(path.clone()));
    }
    #[cfg(feature = "i18n")]
    if let Some(locale) = &request.locale {
        let dir = locale.direction();
        kxed.insert(
            "locale".to_owned(),
            serde_json::Value::String(locale.as_str().to_owned()),
        );
        kxed.insert(
            "dir".to_owned(),
            serde_json::Value::String(dir.as_str().to_owned()),
        );
        kxed.insert("is_rtl".to_owned(), serde_json::Value::Bool(dir.is_rtl()));
    }
    if let serde_json::Value::Object(root) = &mut value {
        root.entry("kxed")
            .or_insert_with(|| serde_json::Value::Object(kxed));
    }
    value
}
