//! 首屏 GET 失败时给浏览器整页打开的结果页。
//! runtime 的 POST 与 WebSocket 不经过首屏路由，不带 `Accept: text/html` 的脚本与探针仍得到 JSON 合同，两者的状态码与 Retry-After 相同。
//! `livecell-failure-*` 按 `builtin_text` 的顺序取：应用目录里这种语言的条目优先，再取本模块的内置目录。

use super::result::Exit;
use super::{
    document_error_response, mount_error_response, mount_retryable, mount_status,
    public_document_message, public_mount_message, public_runtime_message, retry_after_header,
    runtime_error_response, runtime_live_error, runtime_retryable, runtime_status,
};
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_livecell::{Catalog, DocumentError, LivecellRuntime, MountError, RuntimeError, Viewer};
use std::sync::LazyLock;

/// 预渲染的品牌位：HTML 与它登记的样式一起带进页面，只传字符串会丢掉 `panel-brand.css`。
pub(crate) type BrandView = std::sync::Arc<dyn kxed_livecell::RenderSsr + Send + Sync>;

/// 结果页的出口：`home` 是站点或 Panel 首页；`account` 只在注册了 Fly 账户路由、且会话没有当前租户或路径写的是别的租户时给出，用于选租户；
/// `sign_in` 是未登录访客被拒时本页所属 guard 的登录页地址，带着本页地址，登录后回到这里；那个 guard 没有登录页时为 `None`。
#[derive(Default)]
pub(crate) struct Exits {
    pub home: Option<String>,
    pub account: Option<String>,
    pub sign_in: Option<String>,
    /// 装了 Fly 账户路由时账户页顶栏的品牌标识，结果页沿用它，整页打开的失败页才不是一张无归属的白卡。
    pub brand: Option<BrandView>,
}

/// 一次首屏请求的出错上下文；语言只在真正出错时协商。
pub(crate) struct FirstScreen<'a> {
    pub runtime: &'a LivecellRuntime,
    pub headers: &'a HeaderMap,
    pub viewer: &'a Viewer,
    pub exits: &'a Exits,
    pub layout: Option<&'a kxed_livecell::Layout>,
    pub retry_href: &'a str,
}

impl FirstScreen<'_> {
    /// 首屏限流/过载或转发失败时，浏览器请求返回同风格结果页并保留 `Retry-After`；脚本与探针保持原 JSON 响应。
    pub fn status_failure(&self, status: StatusCode, fallback: Response) -> Response {
        if !self.wants_html() {
            return fallback;
        }
        let retry = fallback
            .headers()
            .get(kxed_core::http::header::RETRY_AFTER)
            .cloned();
        let mut response = self.page(status, None);
        if let Some(retry) = retry {
            response
                .headers_mut()
                .insert(kxed_core::http::header::RETRY_AFTER, retry);
        }
        response
    }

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
        let status = StatusCode::from_u16(http_status).unwrap_or(StatusCode::BAD_GATEWAY);
        let retryable = matches!(
            status,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
        );
        if !self.wants_html() {
            let mut response =
                crate::livecell::http::status_with_cookie(http_status, body, session);
            if retryable {
                retry_after_header(&mut response);
            }
            return response;
        }
        let parsed = serde_json::from_slice::<serde_json::Value>(&body).ok();
        let shown = parsed
            .as_ref()
            .filter(|body| body.get("code").is_some())
            .and_then(|body| body.get("error"))
            .and_then(serde_json::Value::as_str);
        let mut response = self.page(status, shown);
        if retryable {
            retry_after_header(&mut response);
        }
        if let Some(session) = session {
            crate::livecell::session_cookie::apply(&mut response, session);
        }
        response
    }

    fn wants_html(&self) -> bool {
        kxed_core::accepts_html(self.headers)
    }

    fn page(&self, status: StatusCode, message: Option<&str>) -> Response {
        let language = self.runtime.language(crate::livecell::locale::negotiate(
            self.runtime,
            self.headers,
        ));
        let t = |key: &str| kxed_livecell::i18n::builtin_text(&language, words(), key, &[]);
        let (title, detail) = match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => (
                "livecell-failure-forbidden",
                "livecell-failure-forbidden-detail",
            ),
            StatusCode::NOT_FOUND => (
                "livecell-failure-not-found",
                "livecell-failure-not-found-detail",
            ),
            StatusCode::SERVICE_UNAVAILABLE => (
                "livecell-failure-unavailable",
                "livecell-failure-unavailable-detail",
            ),
            StatusCode::TOO_MANY_REQUESTS => (
                "livecell-failure-rate-limited",
                "livecell-failure-rate-limited-detail",
            ),
            _ => ("livecell-failure", "livecell-failure-detail"),
        };
        let title = t(title);
        let detail = message.map_or_else(|| t(detail), str::to_string);
        let transient = matches!(
            status,
            StatusCode::TOO_MANY_REQUESTS
                | StatusCode::INTERNAL_SERVER_ERROR
                | StatusCode::BAD_GATEWAY
                | StatusCode::SERVICE_UNAVAILABLE
                | StatusCode::GATEWAY_TIMEOUT
        );
        let refresh = transient.then_some((self.retry_href, "livecell-failure-refresh"));
        let denied = matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN);
        let sign_in = denied
            .then_some(self.exits.sign_in.as_deref())
            .flatten()
            .map(|href| (href, "livecell-failure-sign-in"));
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
        let mut exits: Vec<Exit<'_>> = refresh
            .into_iter()
            .chain(sign_in)
            .chain(account)
            .chain(home)
            .map(|(href, key)| Exit {
                href,
                label: t(key),
            })
            .collect();
        if exits.is_empty() {
            exits.push(Exit {
                href: self.retry_href,
                label: t("livecell-failure-refresh"),
            });
        }
        let html = super::result::document(&super::result::ResultPage {
            lang: language.locale().as_str(),
            dir: language.locale().direction().as_str(),
            status,
            title: &title,
            detail: &detail,
            exits: &exits,
            layout: self.layout,
            brand: self.exits.brand.clone(),
            #[cfg(feature = "livecell-sdui")]
            viewer: self.viewer,
        });
        let mut response = crate::livecell::session_cookie::page_response(html, None);
        *response.status_mut() = status;
        response
    }
}

fn words() -> &'static Catalog {
    static WORDS: LazyLock<Catalog> = LazyLock::new(|| {
        Catalog::builder()
            .add_ftl("en", include_str!("en.ftl"))
            .and_then(|builder| builder.add_ftl("hi", include_str!("hi.ftl")))
            .and_then(|builder| builder.add_ftl("zh-CN", include_str!("zh-CN.ftl")))
            .expect("Livecell failure page catalogs parse")
            .build()
    });
    &WORDS
}
