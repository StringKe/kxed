use crate::i18n::config::LocaleNegotiation;
pub use crate::i18n::preferred::LocaleCookie;
pub(crate) use crate::i18n::preferred::{
    PreferredLocale, detect_https, negotiation_inputs, query_locale,
};
use crate::i18n::route_policy::{extract_path_locale, merge_route_and_site_locale};
use crate::i18n::setup::LanguageSetup;
use crate::i18n::sites::{lookup_layered_message, resolve_site_locale};
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::request::Parts;
use kxed_core::http::{HeaderMap, HeaderValue};
use kxed_core::{AppCtx, AppErr};
use kxed_i18n::{
    Catalog, Language, Locale, LocaleInputs, MessageArg, PageLanguage, TextDirection,
    locale_set_cookie_named, negotiate,
};
use kxed_web_site::SitePolicy;
use std::sync::Arc;

/// handler 参数：按路径语言前缀（`SitePolicy::locale`）、请求上下文注入的用户 `PreferredLocale`、`kxed_locale` cookie 与 `Accept-Language` 协商语言，带应用目录。
/// 取文案写 `language.t(key)`，交给收 `&impl PageLanguage` 的方法时传 `&language`；如需显式覆写用户偏好可继续调用 [`RequestLanguage::prefer`]。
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
    viewer: Option<String>,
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

    pub fn is_rtl(&self) -> bool {
        self.direction().is_rtl()
    }

    pub fn dir_attr(&self) -> &'static str {
        self.direction().as_str()
    }

    pub fn language(&self) -> &Language {
        &self.language
    }

    pub fn into_language(self) -> Language {
        self.language
    }

    /// 当前请求上下文自动感知或显式指定的用户语言偏好。
    pub fn viewer_locale(&self) -> Option<&str> {
        self.viewer.as_deref()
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

    /// 按生效协商策略以给定 `viewer` 重新协商语言；策略为 `UserPreferenceBeforeCookie` 时 `viewer` 优先于游客 Cookie。
    #[must_use]
    pub fn prefer(mut self, viewer: Option<&str>) -> Self {
        self.viewer = viewer
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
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
            viewer: self.viewer.as_deref(),
            accept_language: self.accept_language.as_deref(),
        });
        let locale = negotiate(inputs, supported, default);
        self.language = Language::new(locale, self.language.shared_catalog());
        self
    }

    /// 用户显式切换语言：`tag` 在当前生效的支持语言列表内时返回写语言 cookie 的响应头，否则 `None`。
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

    #[cfg(test)]
    pub(crate) fn negotiate_with_policy(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        policy: Option<&SitePolicy>,
    ) -> Self {
        Self::negotiate_with_request(setup, headers, None, None, policy, None, false)
    }

    #[cfg(any(test, feature = "web-ssr"))]
    pub(crate) fn negotiate_for_ssr(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        request_path: Option<&str>,
        query: Option<&str>,
        policy: Option<&SitePolicy>,
        viewer: Option<&str>,
    ) -> Self {
        Self::negotiate_with_request(setup, headers, request_path, query, policy, viewer, false)
    }

    #[cfg(any(feature = "templates", feature = "debug-bar"))]
    pub(crate) fn negotiate_for_http(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        request_path: Option<&str>,
        query: Option<&str>,
        extensions: &kxed_core::http::Extensions,
    ) -> Self {
        let policy = SitePolicy::from_extensions(extensions).map(Arc::as_ref);
        let viewer = PreferredLocale::from_extensions(extensions);
        Self::negotiate_with_request(
            setup,
            headers,
            request_path,
            query,
            policy,
            viewer.as_deref(),
            false,
        )
    }

    fn negotiate_with_request(
        setup: Arc<LanguageSetup>,
        headers: &HeaderMap,
        request_path: Option<&str>,
        query: Option<&str>,
        policy: Option<&SitePolicy>,
        viewer: Option<&str>,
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
            viewer: None,
            cookie,
            accept_language,
            is_https,
        }
        .prefer(viewer)
    }

    fn trace_origin(&self) -> &'static str {
        if self.path.is_some() {
            return "path_or_query";
        }
        let policy = self.negotiation.unwrap_or_else(|| self.setup.negotiation());
        match policy {
            LocaleNegotiation::UserPreferenceBeforeCookie if self.viewer.is_some() => {
                "user_preference"
            }
            _ if self.cookie.is_some() => "cookie",
            LocaleNegotiation::AcceptLanguage | LocaleNegotiation::DefaultFirst
                if self.viewer.is_some() =>
            {
                "user_preference"
            }
            LocaleNegotiation::AcceptLanguage | LocaleNegotiation::UserPreferenceBeforeCookie
                if self.accept_language.is_some() =>
            {
                "accept_language"
            }
            _ => "default",
        }
    }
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

/// `I18nPlugin` 与 `LivecellPlugin` 都没有注册是装配错误：返回 500、code `state_not_registered`，与 `AppCtx::require_state` 一致。
impl<S: Send + Sync> FromRequestParts<S> for RequestLanguage {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let setup = AppCtx::from_request_parts(parts, state)
            .await?
            .require_state::<LanguageSetup>()?;
        let policy = SitePolicy::from_extensions(&parts.extensions).map(Arc::as_ref);
        let viewer = PreferredLocale::from_extensions(&parts.extensions);
        let is_https = detect_https(parts);
        let lang = Self::negotiate_with_request(
            setup,
            &parts.headers,
            Some(parts.uri.path()),
            parts.uri.query(),
            policy,
            viewer.as_deref(),
            is_https,
        );
        if kxed_core::debug_trace::is_recording() {
            crate::i18n::trace::record_negotiate(
                lang.locale().as_str(),
                lang.dir_attr(),
                lang.trace_origin(),
                lang.catalog_name(),
            );
        }
        Ok(lang)
    }
}
