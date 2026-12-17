use crate::auth::provider::crypto::escape_html;
use crate::auth::provider::service::ConsentPrompt;
use axum::http::{HeaderMap, HeaderName, HeaderValue};

/// 可自定义 OAuth 交互页面的渲染输出（含 HTML 与可选附加响应头如语言偏好 Cookie）。
#[derive(Clone, Debug)]
pub struct OAuthPageResponse {
    pub html: String,
    pub extra_headers: Vec<(HeaderName, HeaderValue)>,
}

impl OAuthPageResponse {
    /// 仅以 HTML 构造页面输出。
    pub fn html(html: impl Into<String>) -> Self {
        Self {
            html: html.into(),
            extra_headers: Vec::new(),
        }
    }

    /// 附加响应头（如 `Set-Cookie`）。
    #[must_use]
    pub fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.extra_headers.push((name, value));
        self
    }
}

/// 渲染 OAuth 同意屏幕的上下文。
pub struct ConsentRenderCtx<'a> {
    pub headers: &'a HeaderMap,
    pub raw_uri: &'a str,
    pub path_prefix: &'a str,
    pub prompt: &'a ConsentPrompt,
}

/// 渲染 OIDC 登出确认页的上下文。
pub struct LogoutConfirmRenderCtx<'a> {
    pub headers: &'a HeaderMap,
    pub raw_uri: &'a str,
    pub path_prefix: &'a str,
    pub csrf_token: &'a str,
}

/// 可插拔 OAuth 交互页面渲染器（用于多语言同意屏、品牌化登出确认与错误页）。
pub trait OAuthPageRenderer: Send + Sync + 'static {
    fn render_consent(&self, ctx: &ConsentRenderCtx<'_>) -> OAuthPageResponse;
    fn render_logout_confirm(&self, ctx: &LogoutConfirmRenderCtx<'_>) -> OAuthPageResponse;
    fn render_logged_out(&self, headers: &HeaderMap, raw_uri: &str) -> OAuthPageResponse;
    fn render_error(
        &self,
        headers: &HeaderMap,
        raw_uri: &str,
        code: &str,
        description: &str,
    ) -> OAuthPageResponse;
}

/// 框架默认 OAuth 页面渲染器（安全转义全部客户端元数据）。
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultOAuthPageRenderer;

impl OAuthPageRenderer for DefaultOAuthPageRenderer {
    fn render_consent(&self, ctx: &ConsentRenderCtx<'_>) -> OAuthPageResponse {
        let prompt = ctx.prompt;
        let prefix = ctx.path_prefix.trim_end_matches('/');
        let client_name = escape_html(&prompt.client_name);
        let csrf = escape_html(&prompt.csrf_token);
        let desc_html = prompt
            .client_description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|d| format!("<p>{}</p>", escape_html(d)))
            .unwrap_or_default();
        let links_html = render_optional_links(
            prompt.client_uri.as_deref(),
            prompt.policy_uri.as_deref(),
        );
        let scopes_html: String = prompt
            .scopes
            .iter()
            .map(|s| format!("<li>{}</li>", escape_html(s)))
            .collect();
        OAuthPageResponse::html(format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>Authorize {client_name}</title></head>\
             <body><h1>Authorize {client_name}</h1>{desc_html}{links_html}\
             <p>The application requests access to the following scopes:</p>\
             <ul>{scopes_html}</ul>\
             <form method=\"post\" action=\"{prefix}/consent\">\
             <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\">\
             <button type=\"submit\" name=\"decision\" value=\"approve\">Approve</button>\
             <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button>\
             </form></body></html>"
        ))
    }

    fn render_logout_confirm(&self, ctx: &LogoutConfirmRenderCtx<'_>) -> OAuthPageResponse {
        let prefix = ctx.path_prefix.trim_end_matches('/');
        let csrf = escape_html(ctx.csrf_token);
        OAuthPageResponse::html(format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>Confirm Sign Out</title></head>\
             <body><h1>Confirm Sign Out</h1>\
             <form method=\"post\" action=\"{prefix}/logout\">\
             <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\">\
             <button type=\"submit\">Sign Out</button>\
             </form></body></html>"
        ))
    }

    fn render_logged_out(&self, _headers: &HeaderMap, _raw_uri: &str) -> OAuthPageResponse {
        OAuthPageResponse::html(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>Signed Out</title></head>\
             <body><h1>Signed Out</h1><p>Your session has been ended.</p></body></html>",
        )
    }

    fn render_error(
        &self,
        _headers: &HeaderMap,
        _raw_uri: &str,
        code: &str,
        description: &str,
    ) -> OAuthPageResponse {
        let code = escape_html(code);
        let description = escape_html(description);
        OAuthPageResponse::html(format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>Authorization Error</title></head>\
             <body><h1>Authorization Error</h1><p><strong>{code}</strong>: {description}</p></body></html>"
        ))
    }
}

fn render_optional_links(client_uri: Option<&str>, policy_uri: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(uri) = client_uri.map(str::trim).filter(|s| !s.is_empty()) {
        let escaped = escape_html(uri);
        parts.push(format!(
            "<a href=\"{escaped}\" target=\"_blank\" rel=\"noopener noreferrer\">Homepage</a>"
        ));
    }
    if let Some(uri) = policy_uri.map(str::trim).filter(|s| !s.is_empty()) {
        let escaped = escape_html(uri);
        parts.push(format!(
            "<a href=\"{escaped}\" target=\"_blank\" rel=\"noopener noreferrer\">Privacy Policy</a>"
        ));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("<p>{}</p>", parts.join(" · "))
    }
}
