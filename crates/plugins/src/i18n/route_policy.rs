//! 路由前缀级独立多语言策略（前后台分离多语言）与 `/{locale}/...` 路径前缀提取/重定向原语。

use crate::i18n::I18nPlugin;
use crate::i18n::config::LocaleNegotiation;
use kxed_core::http::body::Body;
use kxed_core::http::header::{LOCATION, VARY};
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderValue, StatusCode};
use kxed_i18n::Locale;
use kxed_web_site::SiteLocalePolicy;

/// 按路径前缀绑定的独立多语言策略规则（最长路径前缀优先匹配）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteLocaleRule {
    prefix: String,
    policy: SiteLocalePolicy,
    extract_path_prefix: bool,
    negotiation: Option<LocaleNegotiation>,
    cookie_name: Option<String>,
}

impl RouteLocaleRule {
    /// 为指定路径前缀（如 `"/admin"` 或 `"/"`）构造独立多语言策略规则。
    pub fn new(prefix: impl Into<String>, policy: SiteLocalePolicy) -> Self {
        Self {
            prefix: normalize_prefix(&prefix.into()),
            policy,
            extract_path_prefix: false,
            negotiation: None,
            cookie_name: None,
        }
    }

    /// 是否自动从请求路径首段 `/{locale}/...` 提取语言前缀作为最高优先级路径语言。
    #[must_use]
    pub fn with_path_prefix_extraction(mut self, enabled: bool) -> Self {
        self.extract_path_prefix = enabled;
        self
    }

    /// 覆盖本路由组的语言协商模式（例如后台用 `ExplicitOnly`、C 端用 `AcceptLanguage`）。
    #[must_use]
    pub fn with_negotiation(mut self, negotiation: LocaleNegotiation) -> Self {
        self.negotiation = Some(negotiation);
        self
    }

    /// 覆盖本路由组读写的语言 Cookie 名称，防止前后台语言偏好互相覆盖。
    #[must_use]
    pub fn with_cookie_name(mut self, cookie_name: impl Into<String>) -> Self {
        let name = cookie_name.into();
        let trimmed = name.trim();
        self.cookie_name = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub fn policy(&self) -> &SiteLocalePolicy {
        &self.policy
    }

    pub fn is_path_prefix_enabled(&self) -> bool {
        self.extract_path_prefix
    }

    pub fn negotiation(&self) -> Option<LocaleNegotiation> {
        self.negotiation
    }

    pub fn cookie_name(&self) -> Option<&str> {
        self.cookie_name.as_deref()
    }

    pub(crate) fn matches_path(&self, path: &str) -> bool {
        if self.prefix == "/" {
            return true;
        }
        path.strip_prefix(self.prefix.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

impl I18nPlugin {
    /// 为指定路由前缀注册独立的 [`SiteLocalePolicy`]（例如后台 `/admin` 锁定 `zh-CN`，C 端 `/` 开放多语种）。
    #[must_use]
    pub fn with_route_locale_policy(
        self,
        prefix: impl Into<String>,
        policy: SiteLocalePolicy,
    ) -> Self {
        self.with_route_locale_rule(RouteLocaleRule::new(prefix, policy))
    }

    /// 注册带路径前缀提取、独立协商模式或独立 Cookie 名的路由多语言规则（最长前缀优先）。
    #[must_use]
    pub fn with_route_locale_rule(mut self, rule: RouteLocaleRule) -> Self {
        self.route_rules
            .retain(|existing| existing.prefix() != rule.prefix());
        self.route_rules.push(rule);
        self.route_rules
            .sort_by_key(|r| std::cmp::Reverse(r.prefix().len()));
        self
    }
}

/// 从请求路径首段 `/{locale}/...` 提取命中 `supported` 的规范 [`Locale`]，同时返回剥离语言前缀后的剩余路径。
pub fn extract_path_locale(path: &str, supported: &[Locale]) -> Option<(Locale, String)> {
    let trimmed = path.strip_prefix('/')?;
    let (segment, rest) = match trimmed.split_once('/') {
        Some((seg, tail)) => (seg, Some(tail)),
        None => (trimmed, None),
    };
    if segment.is_empty() {
        return None;
    }
    let parsed = Locale::parse(segment).ok()?;
    let matched = supported
        .iter()
        .find(|candidate| **candidate == parsed)
        .or_else(|| {
            supported
                .iter()
                .find(|candidate| candidate.as_str().eq_ignore_ascii_case(parsed.as_str()))
        })?
        .clone();
    let stripped = match rest {
        Some(tail) if !tail.is_empty() => format!("/{tail}"),
        _ => "/".to_owned(),
    };
    Some((matched, stripped))
}

/// 构造 `302 Found` 路径语言前缀重定向响应（目标为 `/{locale}{path}[?query]`，附 `Vary: Accept-Language, Cookie`）。
pub fn build_locale_prefix_redirect(path: &str, query: Option<&str>, locale: &Locale) -> Response {
    let suffix = if path.is_empty() || path == "/" {
        String::new()
    } else if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    let base = format!("/{}{suffix}", locale.as_str());
    let location = match query.filter(|q| !q.is_empty()) {
        Some(q) => HeaderValue::from_str(&format!("{base}?{q}"))
            .unwrap_or_else(|_| HeaderValue::from_str(&base).expect("valid ASCII locale redirect")),
        None => HeaderValue::from_str(&base).expect("valid ASCII locale redirect"),
    };
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::FOUND;
    response.headers_mut().insert(LOCATION, location);
    response
        .headers_mut()
        .insert(VARY, HeaderValue::from_static("Accept-Language, Cookie"));
    response
}

fn normalize_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return "/".to_owned();
    }
    let prefixed = if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    };
    let stripped = prefixed.trim_end_matches('/');
    if stripped.is_empty() {
        "/".to_owned()
    } else {
        stripped.to_owned()
    }
}

/// 合并路由级 `RouteLocaleRule`（基础层）与显式请求 `SitePolicy::locale`（覆盖层）。
pub(crate) fn merge_route_and_site_locale(
    route_policy: Option<&SiteLocalePolicy>,
    site_policy: Option<&SiteLocalePolicy>,
) -> Option<SiteLocalePolicy> {
    match (route_policy, site_policy) {
        (Some(base), Some(overlay)) => {
            let mut merged = base.clone();
            if overlay.default_locale.is_some() {
                merged.default_locale = overlay.default_locale.clone();
            }
            if !overlay.supported_locales.is_empty() {
                merged.supported_locales = overlay.supported_locales.clone();
            }
            if overlay.catalog.is_some() {
                merged.catalog = overlay.catalog.clone();
            }
            Some(merged)
        }
        (None, Some(overlay)) => Some(overlay.clone()),
        (Some(base), None) => Some(base.clone()),
        (None, None) => None,
    }
}
