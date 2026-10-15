use axum::extract::FromRequestParts;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponseParts, ResponseParts};
use kxed_core::{AppCtx, AppErr};
use kxed_i18n::{cookie_locale, locale_set_cookie, I18n, Locale, LocaleInputs, MessageArg};
use std::convert::Infallible;
use std::sync::Arc;

/// handler 参数：按 `kxed_locale` cookie 与 `Accept-Language` 协商出的语言，并能直接取文案。
/// 账户里存了语言偏好时用 [`RequestLocale::prefer`] 重新协商，偏好排在 cookie 之后、请求头之前。
#[derive(Clone)]
pub struct RequestLocale {
    locale: Locale,
    i18n: Arc<I18n>,
    cookie: Option<String>,
    accept_language: Option<String>,
}

impl RequestLocale {
    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    pub fn i18n(&self) -> &I18n {
        &self.i18n
    }

    pub fn t(&self, key: &str) -> String {
        self.i18n.t(&self.locale, key)
    }

    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        self.i18n.t_with(&self.locale, key, args)
    }

    #[must_use]
    pub fn prefer(mut self, viewer: Option<&str>) -> Self {
        self.locale = self.i18n.negotiate(LocaleInputs {
            cookie: self.cookie.as_deref(),
            viewer,
            accept_language: self.accept_language.as_deref(),
        });
        self
    }

    /// 用户显式切换语言：`tag` 是 `i18n.supported` 里的语言时返回写 `kxed_locale` cookie 的响应头，否则 `None`。
    /// 之后的请求按这个 cookie 协商；`secure` 在 HTTPS 下传 `true`。
    pub fn switch_cookie(&self, tag: &str, secure: bool) -> Option<LocaleCookie> {
        let locale = Locale::parse(tag).ok()?;
        if !self.i18n.supported().contains(&locale) {
            return None;
        }
        let value = HeaderValue::from_str(&locale_set_cookie(&locale, secure)).ok()?;
        Some(LocaleCookie { locale, value })
    }

    pub(crate) fn negotiate(i18n: Arc<I18n>, headers: &HeaderMap) -> Self {
        let cookie = headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find_map(cookie_locale)
            .map(str::to_owned);
        let accept_language = headers
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        Self {
            locale: Locale::default(),
            i18n,
            cookie,
            accept_language,
        }
        .prefer(None)
    }
}

impl std::fmt::Debug for RequestLocale {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("RequestLocale")
            .field(&self.locale)
            .finish()
    }
}

/// [`RequestLocale::switch_cookie`] 的结果，放进响应元组即追加一条 `Set-Cookie`。
#[derive(Clone, Debug)]
pub struct LocaleCookie {
    locale: Locale,
    value: HeaderValue,
}

impl LocaleCookie {
    pub fn locale(&self) -> &Locale {
        &self.locale
    }
}

impl IntoResponseParts for LocaleCookie {
    type Error = Infallible;

    fn into_response_parts(self, mut parts: ResponseParts) -> Result<ResponseParts, Self::Error> {
        parts.headers_mut().append(SET_COOKIE, self.value);
        Ok(parts)
    }
}

/// 没有安装 `I18nPlugin` 是装配错误：返回 500、code `state_not_registered`，与 `AppCtx::require_state` 一致。
impl<S: Send + Sync> FromRequestParts<S> for RequestLocale {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let i18n = AppCtx::from_request_parts(parts, state)
            .await?
            .require_state::<I18n>()?;
        Ok(Self::negotiate(i18n, &parts.headers))
    }
}

/// 后台任务与没有请求的上下文按默认语言或给定输入取文案。
pub trait AppCtxI18n {
    fn i18n(&self) -> Result<Arc<I18n>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxI18n for C {
    #[track_caller]
    fn i18n(&self) -> Result<Arc<I18n>, AppErr> {
        self.as_ref().require_state::<I18n>()
    }
}
