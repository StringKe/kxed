use crate::i18n::sites::{lookup_layered_message, resolve_site_locale};
use axum::extract::FromRequestParts;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::uri::Scheme;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponseParts, ResponseParts};
use kxed_core::{AppCtx, AppErr, RequestScheme, SitePolicy};
use kxed_i18n::{
    cookie_locale_named, locale_set_cookie_named, negotiate, Catalog, I18n, Language, Locale,
    LocaleInputs, MessageArg, PageLanguage, TextDirection, LOCALE_COOKIE,
};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

/// 请求语言的协商设置：`i18n.default_locale`、`i18n.supported` 与取文案的目录。`I18nPlugin` 在 start 时按 `i18n.dir` 的目录提供它；没有注册 `I18nPlugin` 时由 `LivecellPlugin` 按页面目录提供，同一个应用里只有一份，API 与页面因此协商出同一种语言。
#[derive(Debug)]
pub struct LanguageSetup {
    default: Locale,
    supported: Vec<Locale>,
    catalog: Option<Arc<Catalog>>,
    site_catalogs: BTreeMap<String, Arc<Catalog>>,
    cookie_name: String,
}

impl LanguageSetup {
    pub fn new(default: Locale, supported: Vec<Locale>, catalog: Option<Arc<Catalog>>) -> Self {
        Self {
            default,
            supported,
            catalog,
            site_catalogs: BTreeMap::new(),
            cookie_name: LOCALE_COOKIE.to_owned(),
        }
    }

    #[must_use]
    pub fn with_cookie_name(mut self, name: impl Into<String>) -> Self {
        self.cookie_name = name.into();
        self
    }

    /// 绑定按站点词库域索引的分层词库表（由 `I18nPlugin` 在启动时注入）。
    #[must_use]
    pub fn with_site_catalogs(mut self, catalogs: BTreeMap<String, Arc<Catalog>>) -> Self {
        self.site_catalogs = catalogs;
        self
    }

    pub fn site_catalog(&self, name: &str) -> Option<Arc<Catalog>> {
        self.site_catalogs.get(name).cloned()
    }

    pub fn cookie_name(&self) -> &str {
        &self.cookie_name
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

/// handler 参数：按路径语言前缀（`SitePolicy::locale`）、`kxed_locale` cookie 与 `Accept-Language` 在 `i18n.supported` 里协商出的语言，带应用目录。
/// 取文案写 `language.t(key)`，交给收 `&impl PageLanguage` 的方法时传 `&language`；账户里存了语言偏好时用 [`RequestLanguage::prefer`] 重新协商。
#[derive(Clone)]
pub struct RequestLanguage {
    language: Language,
    setup: Arc<LanguageSetup>,
    path: Option<String>,
    site_supported: Option<Vec<Locale>>,
    site_default: Option<Locale>,
    site_catalog: Option<Arc<Catalog>>,
    catalog_name: Option<String>,
    cookie: Option<String>,
    accept_language: Option<String>,
    is_https: bool,
}

impl RequestLanguage {
    pub fn locale(&self) -> &Locale {
        self.language.locale()
    }

    pub fn direction(&self) -> TextDirection {
        self.language.direction()
    }

    pub fn language(&self) -> &Language {
        &self.language
    }

    pub fn into_language(self) -> Language {
        self.language
    }

    /// 当前请求生效的站点词库域名称（来自 `SitePolicy.locale.catalog`）；未指定时为 `None`。
    pub fn catalog_name(&self) -> Option<&str> {
        self.catalog_name.as_deref()
    }

    #[cfg(feature = "templates")]
    pub(crate) fn site_catalog(&self) -> Option<Arc<Catalog>> {
        self.site_catalog.clone()
    }

    pub(crate) fn effective_default_locale(&self) -> &Locale {
        self.site_default
            .as_ref()
            .unwrap_or_else(|| self.setup.default_locale())
    }

    #[cfg(feature = "templates")]
    pub(crate) fn effective_supported(&self) -> &[Locale] {
        self.site_supported
            .as_deref()
            .unwrap_or_else(|| self.setup.supported())
    }

    /// 应用目录里的文案：按站点专属词库优先、全局公共词库回退，沿回退链（请求语言、默认语言、`en`），查不到时返回 key。
    pub fn t(&self, key: &str) -> String {
        self.t_with(key, &[])
    }

    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        match self.language.catalog() {
            Some(catalog) => lookup_layered_message(
                catalog,
                self.site_catalog.as_deref(),
                self.locale(),
                self.effective_default_locale(),
                key,
                args,
            ),
            None => match self.site_catalog.as_deref() {
                Some(site) => site.message_with(self.locale(), key, args),
                None => key.to_string(),
            },
        }
    }

    /// 偏好排在路径语言与 cookie 之后、请求头之前。
    #[must_use]
    pub fn prefer(mut self, viewer: Option<&str>) -> Self {
        let supported = self
            .site_supported
            .as_deref()
            .unwrap_or_else(|| self.setup.supported());
        let default = self
            .site_default
            .as_ref()
            .unwrap_or_else(|| self.setup.default_locale());
        let locale = negotiate(
            LocaleInputs {
                path: self.path.as_deref(),
                cookie: self.cookie.as_deref(),
                viewer,
                accept_language: self.accept_language.as_deref(),
            },
            supported,
            default,
        );
        self.language = Language::new(locale, self.language.shared_catalog());
        self
    }

    /// 用户显式切换语言：`tag` 是 `i18n.supported` 里的语言时返回写语言 cookie 的响应头，否则 `None`。
    /// 之后的请求按这个 cookie 协商；`secure` 在 HTTPS 下传 `true`。
    pub fn switch_cookie(&self, tag: &str, secure: bool) -> Option<LocaleCookie> {
        let locale = Locale::parse(tag).ok()?;
        if !self.setup.supported().contains(&locale) {
            return None;
        }
        let value = HeaderValue::from_str(&locale_set_cookie_named(
            self.setup.cookie_name(),
            locale.as_str(),
            secure,
        ))
        .ok()?;
        Some(LocaleCookie { locale, value })
    }

    /// 用户显式切换语言：按当前请求协议（HTTPS 为 `true`，本地/内网 HTTP 为 `false`）自动设置 `Secure` 属性。
    pub fn switch_cookie_auto(&self, tag: &str) -> Option<LocaleCookie> {
        self.switch_cookie(tag, self.is_https)
    }

    #[cfg(any(test, feature = "templates"))]
    pub(crate) fn negotiate_with_policy(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        policy: Option<&SitePolicy>,
    ) -> Self {
        Self::negotiate_with_policy_and_scheme(setup, headers, policy, false)
    }

    fn negotiate_with_policy_and_scheme(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        policy: Option<&SitePolicy>,
        is_https: bool,
    ) -> Self {
        let (cookie, accept_language) = negotiation_inputs(headers, setup.cookie_name());
        let (path, site_supported, site_default) = resolve_site_locale(&setup, policy);
        let catalog_name = policy.and_then(|p| p.locale.catalog.clone());
        let site_catalog = catalog_name
            .as_deref()
            .and_then(|name| setup.site_catalog(name));
        let catalog = setup.catalog.clone();
        Self {
            language: Language::new(Locale::default(), catalog),
            setup,
            path,
            site_supported,
            site_default,
            site_catalog,
            catalog_name,
            cookie,
            accept_language,
            is_https,
        }
        .prefer(None)
    }
}

/// 请求头里的语言 cookie 与 `Accept-Language`，`RequestLanguage` 与校验文案的改写共用。
/// 优先读取当前生效的 `cookie_name`（如 `<slug>_locale`），未命中且不是 `kxed_locale` 时兼容回退读取旧的 `kxed_locale`。
pub(crate) fn negotiation_inputs(
    headers: &HeaderMap,
    cookie_name: &str,
) -> (Option<String>, Option<String>) {
    let read_cookie = |target: &str| {
        headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find_map(|header| cookie_locale_named(header, target))
            .map(str::to_owned)
    };
    let cookie = read_cookie(cookie_name).or_else(|| {
        (cookie_name != LOCALE_COOKIE)
            .then(|| read_cookie(LOCALE_COOKIE))
            .flatten()
    });
    let accept_language = headers
        .get(ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    (cookie, accept_language)
}

fn detect_https(parts: &Parts) -> bool {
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

/// `I18nPlugin` 与 `LivecellPlugin` 都没有注册是装配错误：返回 500、code `state_not_registered`，与 `AppCtx::require_state` 一致。
impl<S: Send + Sync> FromRequestParts<S> for RequestLanguage {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let setup = AppCtx::from_request_parts(parts, state)
            .await?
            .require_state::<LanguageSetup>()?;
        let policy = SitePolicy::from_extensions(&parts.extensions).map(Arc::as_ref);
        let is_https = detect_https(parts);
        Ok(Self::negotiate_with_policy_and_scheme(
            setup,
            &parts.headers,
            policy,
            is_https,
        ))
    }
}
