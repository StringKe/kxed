use kxed_core::RequestScheme;
use kxed_core::http::header::{ACCEPT_LANGUAGE, SET_COOKIE};
use kxed_core::http::request::Parts;
use kxed_core::http::response::{IntoResponseParts, ResponseParts};
use kxed_core::http::uri::Scheme;
use kxed_core::http::{Extensions, HeaderMap, HeaderValue};
use kxed_core::request::RequestContext;
use kxed_i18n::Locale;
use std::convert::Infallible;
use std::sync::Arc;

/// 挂在请求上下文中的当前用户持久化语言偏好（如 `users.preferred_locale`）。
/// 身份中间件注入后，[`crate::i18n::RequestLanguage`] 会自动读取该偏好参与协商，无需 handler 逐个调用 `.prefer(...)`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreferredLocale(String);

impl PreferredLocale {
    /// 构造非空的用户语言偏好；传入空串或纯空白时返回 `None`。
    pub fn new(locale: impl Into<String>) -> Option<Self> {
        let raw = locale.into();
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| Self(trimmed.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 将用户语言偏好附加到 [`RequestContext`]，空值忽略。
    pub fn attach(ctx: &RequestContext, locale: impl Into<String>) {
        if let Some(pref) = Self::new(locale) {
            ctx.attach(Arc::new(pref));
        }
    }

    /// 从 [`RequestContext`] 读取用户语言偏好：优先显式 `PreferredLocale` 附件，其次回退 `Identity::metadata("preferred_locale" | "locale")`。
    pub fn from_request_context(ctx: &RequestContext) -> Option<String> {
        if let Some(pref) = ctx.attachment::<Self>() {
            return Some(pref.as_str().to_owned());
        }
        ctx.identity().and_then(|identity| {
            identity
                .metadata("preferred_locale")
                .or_else(|| identity.metadata("locale"))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
    }

    /// 从 HTTP 请求扩展中提取用户语言偏好（优先直接扩展 `PreferredLocale`，其次 `RequestContext` 附件与身份元数据）。
    pub fn from_extensions(extensions: &Extensions) -> Option<String> {
        if let Some(pref) = extensions.get::<Self>() {
            return Some(pref.as_str().to_owned());
        }
        extensions
            .get::<RequestContext>()
            .and_then(Self::from_request_context)
    }
}

/// [`crate::i18n::RequestLanguage::switch_cookie`] 的结果，放进响应元组即追加一条 `Set-Cookie`。
#[derive(Clone, Debug)]
pub struct LocaleCookie {
    pub(crate) locale: Locale,
    pub(crate) value: HeaderValue,
}

impl LocaleCookie {
    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    #[cfg(test)]
    pub(crate) fn header_value(&self) -> &HeaderValue {
        &self.value
    }
}

impl IntoResponseParts for LocaleCookie {
    type Error = Infallible;

    fn into_response_parts(self, mut parts: ResponseParts) -> Result<ResponseParts, Self::Error> {
        parts.headers_mut().append(SET_COOKIE, self.value);
        Ok(parts)
    }
}

pub(crate) fn query_locale(query: Option<&str>) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (key, val) = pair.split_once('=')?;
        let trimmed = val.trim();
        (key == "locale" && !trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

/// 请求头里的语言 cookie 与 `Accept-Language`，`RequestLanguage` 与校验文案的改写共用。
pub(crate) fn negotiation_inputs(
    headers: &HeaderMap,
    cookie_name: &str,
) -> (Option<String>, Option<String>) {
    let cookie = super::configured_cookie(headers, cookie_name).map(str::to_owned);
    let accept_language = headers
        .get(ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    (cookie, accept_language)
}

pub(crate) fn detect_https(parts: &Parts) -> bool {
    if let Some(scheme) = parts.extensions.get::<RequestScheme>() {
        return scheme.is_https();
    }
    if RequestScheme::from_extensions(&parts.extensions).is_https()
        || parts.uri.scheme() == Some(&Scheme::HTTPS)
    {
        return true;
    }
    parts
        .headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"))
}
