use crate::i18n::config::LocaleNegotiation;
use crate::i18n::route_policy::{extract_path_locale, merge_route_and_site_locale};
use crate::i18n::setup::LanguageSetup;
use crate::i18n::sites::{lookup_layered_message, resolve_site_locale};
use axum::extract::FromRequestParts;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::uri::Scheme;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponseParts, ResponseParts};
use kxed_core::{AppCtx, AppErr, RequestScheme};
use kxed_i18n::{
    cookie_locale_named, locale_set_cookie_named, negotiate, Catalog, Language, Locale,
    LocaleInputs, MessageArg, PageLanguage, TextDirection,
};
use kxed_web_site::SitePolicy;
use std::convert::Infallible;
use std::sync::Arc;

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
    cookie_name: Option<String>,
    negotiation: Option<LocaleNegotiation>,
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
        let out = match self.language.catalog() {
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
        };
        if out == key && kxed_core::debug_trace::is_recording() {
            crate::i18n::trace::record_miss(self.locale().as_str(), key);
        }
        out
    }

    /// 偏好排在路径语言与 cookie 之后、请求头之前；按生效协商策略裁剪 `viewer` 与 `Accept-Language`。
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
        let negotiation = self.negotiation.unwrap_or_else(|| self.setup.negotiation());
        let inputs = negotiation.filter_inputs(LocaleInputs {
            path: self.path.as_deref(),
            cookie: self.cookie.as_deref(),
            viewer,
            accept_language: self.accept_language.as_deref(),
        });
        let locale = negotiate(inputs, supported, default);
        self.language = Language::new(locale, self.language.shared_catalog());
        self
    }

    /// 用户显式切换语言：`tag` 在当前生效的支持语言列表内时返回写语言 cookie 的响应头，否则 `None`。
    /// 之后的请求按这个 cookie 协商；`secure` 在 HTTPS 下传 `true`。
    pub fn switch_cookie(&self, tag: &str, secure: bool) -> Option<LocaleCookie> {
        let locale = Locale::parse(tag).ok()?;
        let supported = self
            .site_supported
            .as_deref()
            .unwrap_or_else(|| self.setup.supported());
        if !supported.contains(&locale) {
            return None;
        }
        let cookie_name = self
            .cookie_name
            .as_deref()
            .unwrap_or_else(|| self.setup.cookie_name());
        let value = HeaderValue::from_str(&locale_set_cookie_named(
            cookie_name,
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

    #[cfg(any(test, feature = "templates", feature = "web-ssr"))]
    pub(crate) fn negotiate_with_policy(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        policy: Option<&SitePolicy>,
    ) -> Self {
        Self::negotiate_with_request(setup, headers, None, None, policy, false)
    }

    fn negotiate_with_request(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        request_path: Option<&str>,
        query: Option<&str>,
        policy: Option<&SitePolicy>,
        is_https: bool,
    ) -> Self {
        let route_rule = request_path.and_then(|p| setup.match_route_locale(p));
        let merged = merge_route_and_site_locale(
            route_rule.map(crate::i18n::RouteLocaleRule::policy),
            policy.map(|p| &p.locale),
        );
        let cookie_name = route_rule.and_then(|r| r.cookie_name().map(str::to_owned));
        let effective_cookie = cookie_name
            .as_deref()
            .unwrap_or_else(|| setup.cookie_name());
        let negotiation = route_rule.and_then(crate::i18n::RouteLocaleRule::negotiation);
        let (cookie, accept_language) = negotiation_inputs(headers, effective_cookie);
        let (site_path, site_supported, site_default) =
            resolve_site_locale(&setup, merged.as_ref());
        let prefix_locale = if site_path.is_none()
            && route_rule.is_some_and(crate::i18n::RouteLocaleRule::is_path_prefix_enabled)
        {
            let supported = site_supported
                .as_deref()
                .unwrap_or_else(|| setup.supported());
            request_path
                .and_then(|p| extract_path_locale(p, supported))
                .map(|(locale, _)| locale.as_str().to_owned())
        } else {
            None
        };
        let path = site_path.or(prefix_locale).or_else(|| query_locale(query));
        let catalog_name = merged.and_then(|p| p.catalog);
        let site_catalog = catalog_name.as_deref().and_then(|n| setup.site_catalog(n));
        let catalog = setup.catalog.clone();
        Self {
            language: Language::new(Locale::default(), catalog),
            setup,
            path,
            site_supported,
            site_default,
            site_catalog,
            catalog_name,
            cookie_name,
            negotiation,
            cookie,
            accept_language,
            is_https,
        }
        .prefer(None)
    }
}

fn query_locale(query: Option<&str>) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (key, val) = pair.split_once('=')?;
        let trimmed = val.trim();
        (key == "locale" && !trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

/// 请求头里的语言 cookie 与 `Accept-Language`，`RequestLanguage` 与校验文案的改写共用。
/// 只读取当前生效的 `cookie_name`（如 `<slug>_locale`），避免同域多应用 cookie 串味。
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
        let lang = Self::negotiate_with_request(
            setup,
            &parts.headers,
            Some(parts.uri.path()),
            parts.uri.query(),
            policy,
            is_https,
        );
        if kxed_core::debug_trace::is_recording() {
            let origin = if lang.path.is_some() {
                "path_or_query"
            } else if lang.cookie.is_some() {
                "cookie"
            } else if lang.accept_language.is_some() {
                "accept_language"
            } else {
                "default"
            };
            crate::i18n::trace::record_negotiate(
                lang.locale().as_str(),
                origin,
                lang.catalog_name(),
            );
        }
        Ok(lang)
    }
}
