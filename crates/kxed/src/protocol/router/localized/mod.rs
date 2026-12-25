//! 路径语言前缀路由 [`Router::localized_routes`] 与根路径语言协商跳转 [`Router::localized_root_redirect`]。

#[cfg(not(feature = "i18n"))]
mod fallback;

use super::{RouteGroup, Router};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, LOCATION, VARY};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use kxed_core::AppCtx;
use kxed_core::crypto::{AppConfig, format_cookie_name};
use kxed_web_site::SitePolicy;
use std::collections::HashSet;
use std::sync::Arc;

impl<Scope> Router<Scope> {
    /// 为 `locales` 中的每个合法 BCP 47 标签挂载 `/{locale}` 前缀子树，并自动绑定单语言 [`SitePolicy::locale`] 供 `RequestLanguage` 以最高路径优先级协商。
    /// 非法标签、重复标签、空列表或 `default_locale` 不在集合内都会收成启动错误。
    pub fn localized_routes(
        &mut self,
        locales: &[&str],
        default_locale: &str,
        build: impl Fn(&mut RouteGroup),
    ) -> &mut Self {
        let (normalized, _) =
            match parse_localized_args("Router::localized_routes", locales, default_locale) {
                Ok(parsed) => parsed,
                Err(error) => {
                    self.startup_errors.push(error);
                    return self;
                }
            };
        for locale in normalized {
            let prefix = format!("/{locale}");
            let policy = SitePolicy::new().with_locale(locale.clone(), [locale]);
            self.group(&prefix, |group| {
                group.with_site_policy(policy);
                build(group);
            });
        }
        self
    }

    /// 在当前作用域根路径（顶层为 `/`，组内为组前缀本身）按生效的 `I18nConfig.cookie_name` 与 `negotiation` 协商语言，返回 `302 Found` 并带 `Vary: Accept-Language` 跳转到 `/{negotiated}`。
    pub fn localized_root_redirect(&mut self, locales: &[&str], default_locale: &str) -> &mut Self {
        let (normalized, default) = match parse_localized_args(
            "Router::localized_root_redirect",
            locales,
            default_locale,
        ) {
            Ok(parsed) => parsed,
            Err(error) => {
                self.startup_errors.push(error);
                return self;
            }
        };
        let state = Arc::new(RootRedirectState::new(
            self.prefix.clone(),
            normalized,
            default,
        ));
        self.get("/", move |request: Request| {
            let state = Arc::clone(&state);
            async move { state.respond(&request) }
        })
    }
}

struct RootRedirectState {
    prefix: String,
    #[cfg(feature = "i18n")]
    supported: Vec<kxed_plugins::i18n::Locale>,
    #[cfg(feature = "i18n")]
    default: kxed_plugins::i18n::Locale,
    #[cfg(not(feature = "i18n"))]
    supported: Vec<String>,
    #[cfg(not(feature = "i18n"))]
    default: String,
}

impl RootRedirectState {
    fn new(prefix: String, locales: Vec<String>, default: String) -> Self {
        #[cfg(feature = "i18n")]
        {
            let supported = locales
                .iter()
                .map(|tag| {
                    kxed_plugins::i18n::Locale::parse(tag)
                        .expect("validated localized_root_redirect locale")
                })
                .collect();
            let default = kxed_plugins::i18n::Locale::parse(&default)
                .expect("validated localized_root_redirect default locale");
            Self {
                prefix,
                supported,
                default,
            }
        }
        #[cfg(not(feature = "i18n"))]
        {
            Self {
                prefix,
                supported: locales,
                default,
            }
        }
    }

    fn respond(&self, request: &Request) -> Response {
        let headers = request.headers();
        let uri = request.uri();
        let (cookie_name, negotiation) = resolve_negotiation(request.extensions(), uri.path());
        let cookie = extract_cookie(headers, &cookie_name);
        let accept_language = headers
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok());
        let negotiated = self.negotiate(cookie.as_deref(), accept_language, negotiation);
        let base_target = format!("{}/{negotiated}", self.prefix);
        let location = match uri.query().filter(|query| !query.is_empty()) {
            Some(query) => {
                HeaderValue::from_str(&format!("{base_target}?{query}")).unwrap_or_else(|_| {
                    HeaderValue::from_str(&base_target).expect("valid ASCII locale path")
                })
            }
            None => HeaderValue::from_str(&base_target).expect("valid ASCII locale path"),
        };
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::FOUND;
        response.headers_mut().insert(LOCATION, location);
        response
            .headers_mut()
            .insert(VARY, HeaderValue::from_static("Accept-Language"));
        response
    }

    #[cfg(feature = "i18n")]
    fn negotiate(
        &self,
        cookie: Option<&str>,
        accept_language: Option<&str>,
        negotiation: kxed_plugins::i18n::LocaleNegotiation,
    ) -> String {
        let inputs = negotiation.filter_inputs(kxed_plugins::i18n::LocaleInputs {
            cookie,
            accept_language,
            ..Default::default()
        });
        kxed_plugins::i18n::negotiate(inputs, &self.supported, &self.default)
            .as_str()
            .to_owned()
    }

    #[cfg(not(feature = "i18n"))]
    fn negotiate(
        &self,
        cookie: Option<&str>,
        accept_language: Option<&str>,
        _negotiation: (),
    ) -> String {
        fallback::negotiate_without_i18n(cookie, accept_language, &self.supported, &self.default)
    }
}

#[cfg(feature = "i18n")]
fn resolve_negotiation(
    extensions: &Extensions,
    request_path: &str,
) -> (String, kxed_plugins::i18n::LocaleNegotiation) {
    use kxed_plugins::i18n::{I18nConfig, LanguageSetup, LocaleNegotiation};

    if let Ok(ctx) = AppCtx::from_extensions(extensions) {
        if let Some(setup) = ctx.state::<LanguageSetup>() {
            let route_rule = setup.match_route_locale(request_path);
            let cookie_name = route_rule
                .and_then(|rule| rule.cookie_name())
                .unwrap_or_else(|| setup.cookie_name())
                .to_owned();
            let negotiation = route_rule
                .and_then(|rule| rule.negotiation())
                .unwrap_or_else(|| setup.negotiation());
            return (cookie_name, negotiation);
        }
        if let Ok(config) = ctx.config::<I18nConfig>() {
            let cookie_name = config
                .cookie_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| default_locale_cookie_name(extensions));
            return (cookie_name, config.negotiation);
        }
    }
    (
        default_locale_cookie_name(extensions),
        LocaleNegotiation::AcceptLanguage,
    )
}

#[cfg(not(feature = "i18n"))]
fn resolve_negotiation(extensions: &Extensions, _request_path: &str) -> (String, ()) {
    (default_locale_cookie_name(extensions), ())
}

fn default_locale_cookie_name(extensions: &Extensions) -> String {
    let prefix = AppCtx::from_extensions(extensions)
        .ok()
        .and_then(|ctx| ctx.config::<AppConfig>().ok())
        .and_then(|app| app.cookie_prefix());
    match prefix {
        Some(prefix) => format_cookie_name(Some(&prefix), "locale"),
        None => "kxed_locale".to_owned(),
    }
}

fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(cookie_name, value)| (cookie_name == name).then(|| value.to_owned()))
}

fn parse_localized_args(
    caller: &str,
    locales: &[&str],
    default_locale: &str,
) -> Result<(Vec<String>, String), String> {
    if locales.is_empty() {
        return Err(format!("{caller}: locales list must not be empty"));
    }
    let mut normalized = Vec::with_capacity(locales.len());
    let mut seen = HashSet::with_capacity(locales.len());
    for raw in locales {
        let canonical = canonicalize_bcp47_tag(raw)
            .ok_or_else(|| format!("{caller}: {raw:?} is not a valid BCP 47 language tag"))?;
        if !seen.insert(canonical.clone()) {
            return Err(format!("{caller}: duplicate locale {canonical:?}"));
        }
        normalized.push(canonical);
    }
    let default = canonicalize_bcp47_tag(default_locale).ok_or_else(|| {
        format!("{caller}: default_locale {default_locale:?} is not a valid BCP 47 language tag")
    })?;
    if !seen.contains(&default) {
        return Err(format!(
            "{caller}: default_locale {default:?} must be listed in locales"
        ));
    }
    Ok((normalized, default))
}

#[cfg(feature = "i18n")]
fn canonicalize_bcp47_tag(tag: &str) -> Option<String> {
    kxed_plugins::i18n::Locale::parse(tag)
        .ok()
        .map(|locale| locale.as_str().to_owned())
}

#[cfg(not(feature = "i18n"))]
fn canonicalize_bcp47_tag(tag: &str) -> Option<String> {
    fallback::canonicalize_bcp47_tag(tag)
}
