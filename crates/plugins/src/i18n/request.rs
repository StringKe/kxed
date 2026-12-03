use axum::extract::FromRequestParts;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponseParts, ResponseParts};
use kxed_core::{AppCtx, AppErr, SitePolicy};
use kxed_i18n::{
    cookie_locale_named, locale_set_cookie_named, negotiate, Catalog, I18n, Language, Locale,
    LocaleInputs, MessageArg, PageLanguage, TextDirection, LOCALE_COOKIE,
};
use std::convert::Infallible;
use std::sync::Arc;

/// 请求语言的协商设置：`i18n.default_locale`、`i18n.supported` 与取文案的目录。`I18nPlugin` 在 start 时按 `i18n.dir` 的目录提供它；没有注册 `I18nPlugin` 时由 `LivecellPlugin` 按页面目录提供，同一个应用里只有一份，API 与页面因此协商出同一种语言。
#[derive(Debug)]
pub struct LanguageSetup {
    default: Locale,
    supported: Vec<Locale>,
    catalog: Option<Arc<Catalog>>,
    cookie_name: String,
}

impl LanguageSetup {
    pub fn new(default: Locale, supported: Vec<Locale>, catalog: Option<Arc<Catalog>>) -> Self {
        Self {
            default,
            supported,
            catalog,
            cookie_name: LOCALE_COOKIE.to_owned(),
        }
    }

    #[must_use]
    pub fn with_cookie_name(mut self, name: impl Into<String>) -> Self {
        self.cookie_name = name.into();
        self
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
    cookie: Option<String>,
    accept_language: Option<String>,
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

    /// 用户显式切换语言：`tag` 是 `i18n.supported` 里的语言时返回写 `kxed_locale` cookie 的响应头，否则 `None`。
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

    pub(crate) fn negotiate_with_policy(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        policy: Option<&SitePolicy>,
    ) -> Self {
        let (cookie, accept_language) = negotiation_inputs(headers, setup.cookie_name());
        let (path, site_supported, site_default) = resolve_site_locale(&setup, policy);
        let catalog = setup.catalog.clone();
        Self {
            language: Language::new(Locale::default(), catalog),
            setup,
            path,
            site_supported,
            site_default,
            cookie,
            accept_language,
        }
        .prefer(None)
    }
}

/// 将前置 `SitePolicy::locale` 解析为路径强语言或站点支持集边界，保证只协商应用已注册目录内的语言。
fn resolve_site_locale(
    setup: &LanguageSetup,
    policy: Option<&SitePolicy>,
) -> (Option<String>, Option<Vec<Locale>>, Option<Locale>) {
    let Some(locale_policy) = policy.map(|policy| &policy.locale) else {
        return (None, None, None);
    };
    let parsed_default = locale_policy
        .default_locale
        .as_deref()
        .and_then(|tag| Locale::parse(tag).ok());
    let mut parsed_supported = Vec::new();
    for tag in &locale_policy.supported_locales {
        if let Ok(locale) = Locale::parse(tag) {
            if !parsed_supported.contains(&locale) {
                parsed_supported.push(locale);
            }
        }
    }
    // 单语言策略（如 `Router::localized_routes` 为 `/{locale}` 挂载的前缀）作为最高优先级路径语言接入协商。
    if parsed_supported.len() == 1
        && parsed_default
            .as_ref()
            .is_none_or(|default| default == &parsed_supported[0])
    {
        return (Some(parsed_supported[0].as_str().to_owned()), None, None);
    }
    let intersected: Vec<Locale> = parsed_supported
        .into_iter()
        .filter(|locale| setup.supported().contains(locale))
        .collect();
    let site_supported = (!intersected.is_empty()).then_some(intersected);
    let effective_supported = site_supported
        .as_deref()
        .unwrap_or_else(|| setup.supported());
    let site_default = parsed_default
        .filter(|locale| effective_supported.contains(locale))
        .or_else(|| {
            site_supported.as_ref().map(|supported| {
                if supported.contains(setup.default_locale()) {
                    setup.default_locale().clone()
                } else {
                    supported[0].clone()
                }
            })
        });
    (None, site_supported, site_default)
}

/// 请求头里的语言 cookie 与 `Accept-Language`，`RequestLanguage` 与校验文案的改写共用。
pub(crate) fn negotiation_inputs(
    headers: &HeaderMap,
    cookie_name: &str,
) -> (Option<String>, Option<String>) {
    let cookie = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|header| cookie_locale_named(header, cookie_name))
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
        let policy = SitePolicy::from_extensions(&parts.extensions).map(Arc::as_ref);
        Ok(Self::negotiate_with_policy(setup, &parts.headers, policy))
    }
}

#[cfg(test)]
mod tests {
    use super::{LanguageSetup, RequestLanguage};
    use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
    use axum::http::HeaderMap;
    use kxed_core::SitePolicy;
    use kxed_i18n::{Locale, TextDirection};
    use std::sync::Arc;

    fn setup(cookie_name: Option<&str>) -> Arc<LanguageSetup> {
        let mut setup = LanguageSetup::new(
            Locale::en(),
            vec![
                Locale::en(),
                Locale::parse("zh-CN").unwrap(),
                Locale::parse("ar").unwrap(),
            ],
            None,
        );
        if let Some(name) = cookie_name {
            setup = setup.with_cookie_name(name);
        }
        Arc::new(setup)
    }

    #[test]
    fn site_policy_single_locale_forces_path_precedence_over_cookie_viewer_and_header() {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, "kxed_locale=zh-CN".parse().unwrap());
        headers.insert(ACCEPT_LANGUAGE, "en;q=1.0".parse().unwrap());
        let policy = SitePolicy::new().with_locale("ar", ["ar"]);
        let language = RequestLanguage::negotiate_with_policy(setup(None), &headers, Some(&policy))
            .prefer(Some("zh-CN"));
        assert_eq!(language.locale().as_str(), "ar");
        assert_eq!(language.direction(), TextDirection::Rtl);
    }

    #[test]
    fn site_policy_multi_locale_bounds_supported_set_and_default() {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT_LANGUAGE, "ar;q=1.0".parse().unwrap());
        let policy = SitePolicy::new().with_locale("zh-CN", ["zh-CN", "en"]);
        let language = RequestLanguage::negotiate_with_policy(setup(None), &headers, Some(&policy));
        assert_eq!(language.locale().as_str(), "zh-CN");
        assert_eq!(language.direction(), TextDirection::Ltr);
    }

    #[test]
    fn custom_cookie_name_reads_and_writes_prefixed_locale_cookie() {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, "kxed_locale=en; acme_locale=zh-CN".parse().unwrap());
        let lang =
            RequestLanguage::negotiate_with_policy(setup(Some("acme_locale")), &headers, None);
        assert_eq!(lang.locale().as_str(), "zh-CN");
        let header = lang.switch_cookie("zh-CN", true).unwrap().value;
        assert!(header.to_str().unwrap().starts_with("acme_locale=zh-CN;"));
    }
}
