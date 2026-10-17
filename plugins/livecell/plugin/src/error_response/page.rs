//! 首屏 GET 失败时给浏览器整页打开的结果页。runtime 的 POST 与 WebSocket 不经过首屏路由，
//! 不带 `Accept: text/html` 的脚本与探针仍得到 JSON 合同，两者的状态码与 Retry-After 相同。

use super::{
    document_error_response, mount_error_response, mount_retryable, mount_status,
    public_document_message, public_mount_message, public_runtime_message, retry_after_header,
    runtime_error_response, runtime_live_error, runtime_retryable, runtime_status,
};
use axum::http::header::ACCEPT;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use kxed_livecell::elements::{
    HtmlA, HtmlBody, HtmlH1, HtmlHead, HtmlHtml, HtmlMain, HtmlMeta, HtmlP, HtmlTitle, ToHtml,
};
use kxed_livecell::{
    Catalog, DocumentError, Html, LivecellRuntime, MountError, RuntimeError, Viewer,
};
use std::sync::LazyLock;

/// 结果页的出口：`home` 是站点或 Panel 首页，`account` 只在 Fly 账户路由已注册时给出，用于换租户。
#[derive(Default)]
pub(crate) struct Exits {
    pub home: Option<String>,
    pub account: Option<String>,
}

/// 一次首屏请求的出错上下文；语言只在真正出错时协商。
pub(crate) struct FirstScreen<'a> {
    pub runtime: &'a LivecellRuntime,
    pub headers: &'a HeaderMap,
    pub viewer: &'a Viewer,
    pub exits: &'a Exits,
}

impl FirstScreen<'_> {
    pub fn mount_failure(&self, error: MountError) -> Response {
        if !self.wants_html() {
            return mount_error_response(error);
        }
        let message = public_mount_message(&error);
        let shown = matches!(error, MountError::Component(_)).then_some(message.as_str());
        let mut response = self.page(mount_status(&error), shown);
        if mount_retryable(&error) {
            retry_after_header(&mut response);
        }
        response
    }

    pub fn document_failure(&self, error: &DocumentError) -> Response {
        if !self.wants_html() {
            return document_error_response(error);
        }
        // 渲染失败的原文只进本进程日志，页面给固定文案。
        let _ = public_document_message(error);
        self.page(StatusCode::INTERNAL_SERVER_ERROR, None)
    }

    pub fn runtime_failure(&self, error: RuntimeError) -> Response {
        if !self.wants_html() {
            return runtime_error_response(error);
        }
        let message = public_runtime_message(&error);
        let shown = runtime_live_error(&error)
            .is_some()
            .then_some(message.as_str());
        let mut response = self.page(runtime_status(&error), shown);
        if runtime_retryable(&error) {
            retry_after_header(&mut response);
        }
        response
    }

    /// owner 侧失败的 body 是 `forward::error_body` 的 `{error, code}`：只有带 code 的组件错误文案面向用户。
    pub fn forwarded_failure(
        &self,
        http_status: u16,
        body: bytes::Bytes,
        session: Option<&str>,
    ) -> Response {
        if !self.wants_html() {
            return crate::http::status_with_cookie(http_status, body, session);
        }
        let status = StatusCode::from_u16(http_status).unwrap_or(StatusCode::BAD_GATEWAY);
        let parsed = serde_json::from_slice::<serde_json::Value>(&body).ok();
        let shown = parsed
            .as_ref()
            .filter(|body| body.get("code").is_some())
            .and_then(|body| body.get("error"))
            .and_then(serde_json::Value::as_str);
        let mut response = self.page(status, shown);
        if let Some(session) = session {
            crate::session_cookie::apply(&mut response, session);
        }
        response
    }

    fn wants_html(&self) -> bool {
        self.headers
            .get_all(ACCEPT)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .filter_map(|item| item.split(';').next())
            .any(|media| media.trim().eq_ignore_ascii_case("text/html"))
    }

    fn page(&self, status: StatusCode, message: Option<&str>) -> Response {
        let locale = crate::locale::negotiate(self.runtime, self.headers, self.viewer);
        let t = |key: &str| words().message(&locale, key);
        let (title, detail) = match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => (
                "livecell-failure-forbidden",
                "livecell-failure-forbidden-detail",
            ),
            StatusCode::NOT_FOUND => (
                "livecell-failure-not-found",
                "livecell-failure-not-found-detail",
            ),
            StatusCode::SERVICE_UNAVAILABLE | StatusCode::TOO_MANY_REQUESTS => (
                "livecell-failure-unavailable",
                "livecell-failure-unavailable-detail",
            ),
            _ => ("livecell-failure", "livecell-failure-detail"),
        };
        let title = t(title);
        let detail = message.map_or_else(|| t(detail), str::to_string);
        let account = (status == StatusCode::FORBIDDEN)
            .then_some(self.exits.account.as_deref())
            .flatten()
            .map(|href| (href, "livecell-failure-account"));
        let home = self
            .exits
            .home
            .as_deref()
            .filter(|home| account.is_none_or(|(href, _)| href != *home))
            .map(|href| (href, "livecell-failure-home"));
        let links = account.into_iter().chain(home).map(|(href, key)| {
            HtmlP::new()
                .child(HtmlA::new().href(href).child(Html::text(&t(key))))
                .to_html()
        });
        let main = HtmlMain::new()
            .child(HtmlH1::new().child(Html::text(&title)))
            .child(HtmlP::new().child(Html::text(&detail)))
            .children(links);
        let head = HtmlHead::new()
            .child(HtmlMeta::new().charset("utf-8"))
            .child(
                HtmlMeta::new()
                    .name("viewport")
                    .content("width=device-width,initial-scale=1"),
            )
            .child(HtmlTitle::new().child(Html::text(&title)));
        let document = HtmlHtml::new()
            .lang(locale.to_string())
            .child(head)
            .child(HtmlBody::new().child(main))
            .to_html();
        let html = format!("<!doctype html>{}", document.into_string());
        let mut response = crate::session_cookie::page_response(html, None);
        *response.status_mut() = status;
        response
    }
}

fn words() -> &'static Catalog {
    static WORDS: LazyLock<Catalog> = LazyLock::new(|| {
        Catalog::builder()
            .add_ftl("en", include_str!("en.ftl"))
            .and_then(|builder| builder.add_ftl("zh-CN", include_str!("zh-CN.ftl")))
            .expect("Livecell failure page catalogs parse")
            .build()
    });
    &WORDS
}
