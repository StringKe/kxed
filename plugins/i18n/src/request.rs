use axum::extract::FromRequestParts;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponseParts, ResponseParts};
use kxed_core::{AppCtx, AppErr};
use kxed_i18n::{
    cookie_locale, locale_set_cookie, negotiate, Catalog, I18n, Language, Locale, LocaleInputs,
    MessageArg, PageLanguage,
};
use std::convert::Infallible;
use std::sync::Arc;

/// 请求语言的协商设置：`i18n.default_locale`、`i18n.supported` 与取文案的目录。`I18nPlugin` 在 start 时按 `i18n.dir` 的目录提供它；
/// 没有注册 `I18nPlugin` 时由 `LivecellPlugin` 按页面目录提供，同一个应用里只有一份，API 与页面因此协商出同一种语言。
#[derive(Debug)]
pub struct LanguageSetup {
    default: Locale,
    supported: Vec<Locale>,
    catalog: Option<Arc<Catalog>>,
}

impl LanguageSetup {
    pub fn new(default: Locale, supported: Vec<Locale>, catalog: Option<Arc<Catalog>>) -> Self {
        Self {
            default,
            supported,
            catalog,
        }
    }

    pub fn default_locale(&self) -> &Locale {
        &self.default
    }

    pub fn supported(&self) -> &[Locale] {
        &self.supported
    }

    pub fn negotiate(&self, inputs: LocaleInputs<'_>) -> Locale {
        negotiate(inputs, &self.supported, &self.default)
    }
}

impl From<&I18n> for LanguageSetup {
    fn from(i18n: &I18n) -> Self {
        Self::new(
            i18n.default_locale().clone(),
            i18n.supported().to_vec(),
            Some(i18n.shared_catalog()),
        )
    }
}

/// handler 参数：按 `kxed_locale` cookie 与 `Accept-Language` 在 `i18n.supported` 里协商出的语言，带应用目录。
/// 取文案写 `language.t(key)`，交给收 `&impl PageLanguage` 的方法时传 `&language`；账户里存了语言偏好时用 [`RequestLanguage::prefer`] 重新协商。
#[derive(Clone)]
pub struct RequestLanguage {
    language: Language,
    setup: Arc<LanguageSetup>,
    cookie: Option<String>,
    accept_language: Option<String>,
}

impl RequestLanguage {
    pub fn locale(&self) -> &Locale {
        self.language.locale()
    }

    pub fn language(&self) -> &Language {
        &self.language
    }

    pub fn into_language(self) -> Language {
        self.language
    }

    /// 应用目录里的文案，沿目录的回退链（请求语言、默认语言、`en`），查不到时返回 key。
    pub fn t(&self, key: &str) -> String {
        self.t_with(key, &[])
    }

    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        match self.language.catalog() {
            Some(catalog) => catalog.message_with(self.locale(), key, args),
            None => key.to_string(),
        }
    }

    /// 偏好排在 cookie 之后、请求头之前。
    #[must_use]
    pub fn prefer(mut self, viewer: Option<&str>) -> Self {
        let locale = self.setup.negotiate(LocaleInputs {
            cookie: self.cookie.as_deref(),
            viewer,
            accept_language: self.accept_language.as_deref(),
        });
        self.language = Language::new(locale, self.language.shared_catalog());
        self
    }

    /// 用户显式切换语言：`tag` 是 `i18n.supported` 里的语言时返回写 `kxed_locale` cookie 的响应头，否则 `None`。
    /// 之后的请求按这个 cookie 协商；`secure` 在 HTTPS 下传 `true`。
    pub fn switch_cookie(&self, tag: &str, secure: bool) -> Option<LocaleCookie> {
        let locale = Locale::parse(tag).ok()?;
        if !self.setup.supported().contains(&locale) {
            return None;
        }
        let value = HeaderValue::from_str(&locale_set_cookie(&locale, secure)).ok()?;
        Some(LocaleCookie { locale, value })
    }

    pub(crate) fn negotiate(setup: Arc<LanguageSetup>, headers: &HeaderMap) -> Self {
        let (cookie, accept_language) = negotiation_inputs(headers);
        let catalog = setup.catalog.clone();
        Self {
            language: Language::new(Locale::default(), catalog),
            setup,
            cookie,
            accept_language,
        }
        .prefer(None)
    }
}

/// 请求头里的 `kxed_locale` cookie 与 `Accept-Language`，`RequestLanguage` 与校验文案的改写共用。
pub(crate) fn negotiation_inputs(headers: &HeaderMap) -> (Option<String>, Option<String>) {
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
    (cookie, accept_language)
}

impl PageLanguage for RequestLanguage {
    fn locale(&self) -> &Locale {
        self.language.locale()
    }

    fn catalog(&self) -> Option<&Catalog> {
        self.language.catalog()
    }
}

impl std::fmt::Debug for RequestLanguage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("RequestLanguage")
            .field(self.locale())
            .finish()
    }
}

/// [`RequestLanguage::switch_cookie`] 的结果，放进响应元组即追加一条 `Set-Cookie`。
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

/// `I18nPlugin` 与 `LivecellPlugin` 都没有注册是装配错误：返回 500、code `state_not_registered`，与 `AppCtx::require_state` 一致。
impl<S: Send + Sync> FromRequestParts<S> for RequestLanguage {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let setup = AppCtx::from_request_parts(parts, state)
            .await?
            .require_state::<LanguageSetup>()?;
        Ok(Self::negotiate(setup, &parts.headers))
    }
}
