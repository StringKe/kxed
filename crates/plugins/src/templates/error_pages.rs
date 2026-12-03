use crate::templates::Templates;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use kxed_core::{AppErrCode, RequestContext, SitePolicy};
use minijinja::ErrorKind;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

/// `TemplatesPlugin::with_error_pages` 的渲染器：浏览器请求的 4xx、5xx 换成 `<dir>/<status>.html`，没有时取 `<dir>/4xx.html` 或 `<dir>/5xx.html`。
/// 多站点场景下优先按 `SitePolicy.template.error_pages`、站点配置 `error_pages` 与站点命名空间渲染品牌错误页，未命中时回退默认错误页。
pub(crate) struct ErrorPages {
    default_dir: Option<String>,
    templates: Arc<Templates>,
    /// 每个状态码的缺模板或渲染失败只 warn 一次，扫描器打出的大量 404 不刷屏。
    warned: Mutex<HashSet<u16>>,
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
        let request_id = prefers_html(request.headers()).then(|| {
            request
                .extensions()
                .get::<RequestContext>()
                .map(|context| context.request_id().to_owned())
        });
        let mut response = next.run(request).await;
        if !replaceable(&response) {
            return response;
        }
        let targets = pages.resolve_targets(policy.as_deref());
        if targets.is_empty() {
            return response;
        }
        // 同一个错误按 Accept 给出 HTML 或原响应，两种表示都要告诉缓存按 Accept 区分。
        response
            .headers_mut()
            .append(VARY, HeaderValue::from_static("accept"));
        match request_id {
            Some(request_id) => pages.replace(response, request_id, &targets),
            None => response,
        }
    }

    /// 模板只拿到状态码、`AppErr` 的 code 与 request id，`AppErr` 的 message 不进页面。
    fn replace(
        &self,
        response: Response,
        request_id: Option<String>,
        targets: &[(Option<&str>, &str)],
    ) -> Response {
        let status = response.status();
        let code = response
            .extensions()
            .get::<AppErrCode>()
            .map(AppErrCode::as_str);
        // 没有的值不放进上下文：未定义变量打印为空、`{% if code %}` 为假，null 会被打印成 `None`。
        let mut context = serde_json::Map::new();
        context.insert("status".to_owned(), status.as_u16().into());
        if let Some(code) = code {
            context.insert("code".to_owned(), code.into());
        }
        if let Some(request_id) = request_id {
            context.insert("request_id".to_owned(), request_id.into());
        }
        let context = serde_json::Value::Object(context);
        let page = match self.render(status, &context, targets) {
            Ok(page) => page,
            Err(reason) => {
                self.warn_once(status, &reason);
                return response;
            }
        };
        let (mut parts, _unsent) = response.into_parts();
        parts.headers.remove(CONTENT_LENGTH);
        parts.headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        Response::from_parts(parts, Body::from(page))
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
                let rendered = match namespace {
                    Some(ns) => self.templates.render_body_for_site(Some(ns), name, context),
                    None => self.templates.render_body_base(name, context),
                };
                match rendered {
                    Ok(page) => return Ok(page),
                    Err(error) if error.kind() == ErrorKind::TemplateNotFound => {
                        tried.push(name.clone());
                    }
                    Err(error) => return Err(format!("template {name:?}: {error:#}")),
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

/// 只换框架与 handler 给出的非 HTML 错误响应；handler 自己渲染的错误页原样发出。
fn replaceable(response: &Response) -> bool {
    let status = response.status();
    let html = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            let media = value.split(';').next().unwrap_or_default().trim();
            media.eq_ignore_ascii_case("text/html")
        });
    (status.is_client_error() || status.is_server_error()) && !html
}

/// `text/html` 的 q 值不低于其他任何具体媒体类型时才算首选；通配不参与比较，只写 `*/*` 的 `fetch` 与 curl 不算。
fn prefers_html(headers: &HeaderMap) -> bool {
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
        } else if !media.ends_with("/*") {
            other = other.max(quality);
        }
    }
    html > 0.0 && html >= other
}

#[cfg(test)]
mod tests {
    use super::prefers_html;
    use axum::http::header::ACCEPT;
    use axum::http::HeaderMap;

    fn prefers(values: &[&str]) -> bool {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(ACCEPT, value.parse().unwrap());
        }
        prefers_html(&headers)
    }

    #[test]
    fn error_pages_follow_the_first_choice_of_accept() {
        assert!(prefers(&[
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
        ]));
        assert!(prefers(&["application/json;q=0.5", "Text/HTML"]));
        assert!(!prefers(&[]));
        assert!(!prefers(&["*/*"]));
        assert!(!prefers(&["application/json"]));
        assert!(!prefers(&["application/json, text/html;q=0.9"]));
        assert!(!prefers(&["text/html;q=0"]));
    }
}
