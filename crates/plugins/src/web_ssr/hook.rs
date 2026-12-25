use crate::web_ssr::context::KxedSsrContext;
use crate::web_ssr::cookie::SsrSetCookie;
use futures_util::future::BoxFuture;
use kxed_core::http::{HeaderMap, HeaderName, HeaderValue};
use kxed_core::{AppCtx, AppErr};
use serde_json::Value;
use std::collections::BTreeMap;

/// `SsrContributor` 执行上下文：提供当前请求上下文、头、暴露 Cookie 与基础 `KxedSsrContext`。
pub struct SsrContributeCtx<'a> {
    pub app_ctx: &'a AppCtx,
    pub url: &'a str,
    pub method: &'a str,
    pub headers: &'a HeaderMap,
    pub cookies: &'a BTreeMap<String, String>,
    pub context: &'a KxedSsrContext,
}

/// 单个 `SsrContributor` 产出的命名空间数据、脱水控制标志与附加响应头/Cookie。
#[derive(Clone, Debug, Default)]
pub struct SsrContribution {
    pub data: Value,
    pub hydrate: bool,
    pub headers: Vec<(HeaderName, HeaderValue)>,
    pub cookies: Vec<SsrSetCookie>,
}

impl SsrContribution {
    pub fn new(data: Value, hydrate: bool) -> Self {
        Self {
            data,
            hydrate,
            headers: Vec::new(),
            cookies: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.push((name, value));
        self
    }

    #[must_use]
    pub fn with_cookie(mut self, cookie: SsrSetCookie) -> Self {
        self.cookies.push(cookie);
        self
    }
}

/// SSR 上下文扩展贡献者：向 `req.context.plugins[namespace]` 注入结构化数据并可附加响应头/Cookie。
pub trait SsrContributor: Send + Sync + 'static {
    fn namespace(&self) -> &str;

    /// 升序执行（默认 `0`）。
    fn priority(&self) -> i32 {
        0
    }

    fn contribute<'a>(
        &'a self,
        ctx: &'a SsrContributeCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrContribution, AppErr>>;
}

/// 语义对齐 Livecell `DocumentHook` 的 5 个 SSR HTML 文档挂载槽位。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SsrDocumentHookSlot {
    HtmlAttrs,
    HeadStart,
    HeadEnd,
    BodyStart,
    BodyEnd,
}

/// `SsrDocumentHook` 执行上下文，自动携带当次请求随机 `csp_nonce`。
pub struct SsrDocumentHookCtx<'a> {
    pub app_ctx: &'a AppCtx,
    pub url: &'a str,
    pub cookies: &'a BTreeMap<String, String>,
    pub context: &'a KxedSsrContext,
    pub csp_nonce: Option<&'a str>,
}

/// `SsrDocumentHook` 单槽位输出结果。
#[derive(Clone, Debug, Default)]
pub struct SsrHookOutput {
    pub html: String,
    pub attrs: BTreeMap<String, String>,
}

impl SsrHookOutput {
    pub fn html(html: impl Into<String>) -> Self {
        Self {
            html: html.into(),
            attrs: BTreeMap::new(),
        }
    }

    pub fn attrs(attrs: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            html: String::new(),
            attrs: attrs.into_iter().collect(),
        }
    }
}

/// SSR 文档槽位注入扩展：零侵入向 `<html>` 属性及 `<head>` / `<body>` 首尾注入片段，自动绑定 `cspNonce`。
pub trait SsrDocumentHook: Send + Sync + 'static {
    fn slot(&self) -> SsrDocumentHookSlot;

    /// 升序执行（默认 `0`）。
    fn priority(&self) -> i32 {
        0
    }

    /// 是否在不经 SSR 渲染的壳页路径（`unrendered_routes` 及 SSR 失败退回壳页）同样执行；默认 `false`。
    fn apply_to_unrendered(&self) -> bool {
        false
    }

    fn render<'a>(
        &'a self,
        ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrHookOutput, AppErr>>;
}

/// 将任意现有 `SsrDocumentHook` 包装为同时在未渲染壳页路径生效的钩子。
pub(crate) struct UnrenderedDocumentHook<H>(pub(crate) H);

impl<H: SsrDocumentHook> SsrDocumentHook for UnrenderedDocumentHook<H> {
    fn slot(&self) -> SsrDocumentHookSlot {
        self.0.slot()
    }

    fn priority(&self) -> i32 {
        self.0.priority()
    }

    fn apply_to_unrendered(&self) -> bool {
        true
    }

    fn render<'a>(
        &'a self,
        ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrHookOutput, AppErr>> {
        self.0.render(ctx)
    }
}
