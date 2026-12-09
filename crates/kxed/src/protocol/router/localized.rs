//! 路径语言前缀路由 [`Router::localized_routes`] 与根路径语言协商跳转 [`Router::localized_root_redirect`]。

use super::{RouteGroup, Router};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE, LOCATION, VARY};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use kxed_core::crypto::{format_cookie_name, AppConfig};
use kxed_core::AppCtx;
use kxed_web_site::SitePolicy;
use std::collections::HashSet;
use std::sync::Arc;

#[cfg(not(feature = "i18n"))]
const MAX_LOCALE_BYTES: usize = 64;
#[cfg(not(feature = "i18n"))]
const MAX_ACCEPT_LANGUAGE_BYTES: usize = 1024;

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

    /// 在当前作用域根路径（顶层为 `/`，组内为组前缀本身）按 `Accept-Language` 协商语言，返回 `302 Found` 并带 `Vary: Accept-Language` 跳转到 `/{negotiated}`。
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
        let cookie_name = locale_cookie_name(request.extensions());
        let cookie = extract_cookie(headers, &cookie_name);
        let accept_language = headers
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok());
        let negotiated = self.negotiate(cookie.as_deref(), accept_language);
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
    fn negotiate(&self, cookie: Option<&str>, accept_language: Option<&str>) -> String {
        kxed_plugins::i18n::negotiate(
            kxed_plugins::i18n::LocaleInputs {
                cookie,
                accept_language,
                ..Default::default()
            },
            &self.supported,
            &self.default,
        )
        .as_str()
        .to_owned()
    }

    #[cfg(not(feature = "i18n"))]
    fn negotiate(&self, cookie: Option<&str>, accept_language: Option<&str>) -> String {
        if let Some(tag) = cookie.and_then(canonicalize_bcp47_tag) {
            if let Some(matched) = match_locale(&tag, &self.supported) {
                return matched.to_owned();
            }
        }
        let Some(header) =
            accept_language.filter(|header| header.len() <= MAX_ACCEPT_LANGUAGE_BYTES)
        else {
            return self.default.clone();
        };
        for requested in parse_accept_language(header) {
            if let Some(matched) = match_locale(&requested, &self.supported) {
                return matched.to_owned();
            }
        }
        self.default.clone()
    }
}

fn locale_cookie_name(extensions: &Extensions) -> String {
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
    let tag = tag.trim();
    if tag.is_empty()
        || tag.len() > MAX_LOCALE_BYTES
        || !tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    let mut parts = tag.split('-');
    let language = parts.next()?;
    if !((2..=3).contains(&language.len()) || (5..=8).contains(&language.len()))
        || !language.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return None;
    }
    let mut canonical = vec![language.to_ascii_lowercase()];
    let mut has_script = false;
    let mut has_region = false;
    let mut in_variants = false;
    for subtag in parts {
        if subtag.is_empty() {
            return None;
        }
        let len = subtag.len();
        let all_alpha = subtag.bytes().all(|byte| byte.is_ascii_alphabetic());
        let all_digit = subtag.bytes().all(|byte| byte.is_ascii_digit());
        if !has_script && !has_region && !in_variants && len == 4 && all_alpha {
            let mut chars = subtag.chars();
            let first = chars.next()?.to_ascii_uppercase();
            let rest: String = chars.map(|ch| ch.to_ascii_lowercase()).collect();
            canonical.push(format!("{first}{rest}"));
            has_script = true;
        } else if !has_region
            && !in_variants
            && ((len == 2 && all_alpha) || (len == 3 && all_digit))
        {
            canonical.push(subtag.to_ascii_uppercase());
            has_region = true;
        } else if (5..=8).contains(&len) || (len == 4 && subtag.as_bytes()[0].is_ascii_digit()) {
            canonical.push(subtag.to_ascii_lowercase());
            in_variants = true;
        } else {
            return None;
        }
    }
    Some(canonical.join("-"))
}

#[cfg(not(feature = "i18n"))]
fn parse_accept_language(header: &str) -> Vec<String> {
    let mut ranges: Vec<(f32, String)> = header
        .split(',')
        .filter_map(|range| {
            let mut parts = range.split(';');
            let tag = canonicalize_bcp47_tag(parts.next()?)?;
            let weight = match parts.find_map(|part| {
                let part = part.trim();
                part.strip_prefix("q=").or_else(|| part.strip_prefix("Q="))
            }) {
                Some(value) => value.trim().parse::<f32>().ok()?,
                None => 1.0,
            };
            (weight > 0.0 && weight <= 1.0).then_some((weight, tag))
        })
        .collect();
    ranges.sort_by(|left, right| right.0.total_cmp(&left.0));
    ranges.into_iter().map(|(_, tag)| tag).collect()
}

#[cfg(not(feature = "i18n"))]
fn match_locale<'a>(requested: &str, supported: &'a [String]) -> Option<&'a str> {
    let mut current = requested;
    loop {
        if let Some(found) = supported
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(current))
        {
            return Some(found.as_str());
        }
        match current.rfind('-') {
            Some(index) => current = &current[..index],
            None => break,
        }
    }
    let primary = requested.split('-').next()?;
    supported
        .iter()
        .find(|candidate| {
            candidate
                .split('-')
                .next()
                .is_some_and(|language| language.eq_ignore_ascii_case(primary))
        })
        .map(String::as_str)
}
