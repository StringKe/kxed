use axum::http::header::{CACHE_CONTROL, COOKIE, SET_COOKIE, VARY};
use axum::http::{HeaderMap, HeaderValue};
use kxed_core::crypto::{Cookie, SameSite};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const DEFAULT_AUTH_COOKIE_NAMES: &[&str] = &[
    "id",
    "kxed_session",
    "kxed_sso",
    "session",
    "session_id",
    "sid",
    "auth_token",
    "access_token",
    "refresh_token",
    "__Host-id",
    "__Secure-id",
    "__Host-session",
    "__Secure-session",
    "__Host-kxed_session",
    "__Secure-kxed_session",
];

/// JS 侧传入或插件产出的结构化 `Set-Cookie` 描述。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SsrSetCookie {
    pub name: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secure: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_site: Option<String>,
}

impl SsrSetCookie {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            path: Some("/".to_owned()),
            domain: None,
            max_age: None,
            http_only: None,
            secure: None,
            same_site: Some("Lax".to_owned()),
        }
    }

    pub fn to_header_value(&self) -> Result<HeaderValue, String> {
        if !is_valid_cookie_name(&self.name) {
            return Err(format!("invalid cookie name: {:?}", self.name));
        }
        if self.value.contains(['\r', '\n', '\0']) {
            return Err("cookie value contains control characters".to_owned());
        }
        let mut cookie = Cookie::new(self.name.clone(), self.value.clone());
        if let Some(path) = &self.path {
            if path.contains(['\r', '\n', '\0', ';']) {
                return Err("cookie path contains invalid characters".to_owned());
            }
            cookie.set_path(path.clone());
        }
        if let Some(domain) = &self.domain {
            if domain.contains(['\r', '\n', '\0', ';']) {
                return Err("cookie domain contains invalid characters".to_owned());
            }
            cookie.set_domain(domain.clone());
        }
        if let Some(http_only) = self.http_only {
            cookie.set_http_only(http_only);
        }
        if let Some(secure) = self.secure {
            cookie.set_secure(secure);
        }
        if let Some(same_site) = &self.same_site {
            let parsed = match same_site.to_ascii_lowercase().as_str() {
                "strict" => SameSite::Strict,
                "lax" => SameSite::Lax,
                "none" => SameSite::None,
                other => return Err(format!("invalid sameSite attribute: {other}")),
            };
            cookie.set_same_site(parsed);
        }
        let mut encoded = cookie.encoded().to_string();
        if let Some(max_age) = self.max_age {
            encoded.push_str(&format!("; Max-Age={max_age}"));
        }
        let mut val = HeaderValue::from_str(&encoded).map_err(|err| err.to_string())?;
        val.set_sensitive(true);
        Ok(val)
    }
}

fn is_valid_cookie_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(
                    b,
                    b'(' | b')'
                        | b'<'
                        | b'>'
                        | b'@'
                        | b','
                        | b';'
                        | b':'
                        | b'\\'
                        | b'"'
                        | b'/'
                        | b'['
                        | b']'
                        | b'?'
                        | b'='
                        | b'{'
                        | b'}'
                )
        })
}

/// 控制哪些请求 Cookie 允许注入 `req.cookies`，默认自动剔除框架 `HttpOnly` 认证会话 Cookie。
#[derive(Clone, Debug)]
pub struct SsrCookiePolicy {
    allow_cookies: Option<BTreeSet<String>>,
    deny_cookies: BTreeSet<String>,
    auth_cookies: BTreeSet<String>,
    expose_all_cookies: bool,
}

impl Default for SsrCookiePolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl SsrCookiePolicy {
    pub fn new() -> Self {
        Self {
            allow_cookies: None,
            deny_cookies: BTreeSet::new(),
            auth_cookies: DEFAULT_AUTH_COOKIE_NAMES
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            expose_all_cookies: false,
        }
    }

    #[must_use]
    pub fn allow_cookies<I>(mut self, names: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        let set = self.allow_cookies.get_or_insert_with(BTreeSet::new);
        set.extend(names.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn deny_cookies<I>(mut self, names: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.deny_cookies.extend(names.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn expose_all_cookies(mut self, expose: bool) -> Self {
        self.expose_all_cookies = expose;
        self
    }

    /// 登记运行期发现的框架认证 Cookie 名（例如 `session.cookie.name` 与站点覆写名）。
    pub fn register_auth_cookie(&mut self, name: impl Into<String>) {
        self.auth_cookies.insert(name.into());
    }

    pub fn should_expose(&self, name: &str) -> bool {
        if self.deny_cookies.contains(name) {
            return false;
        }
        if !self.expose_all_cookies && self.is_auth_cookie(name) {
            return false;
        }
        match &self.allow_cookies {
            Some(allowed) => allowed.contains(name),
            None => true,
        }
    }

    fn is_auth_cookie(&self, name: &str) -> bool {
        self.auth_cookies.contains(name)
            || self
                .auth_cookies
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known))
    }

    /// 从请求头提取受策略管控的 Cookie 键值表，返回 `(exposed_cookies, had_any_request_cookies)`。
    pub fn extract(
        &self,
        headers: &HeaderMap,
        extra_auth_names: &[String],
    ) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for header in headers.get_all(COOKIE) {
            let Ok(text) = header.to_str() else {
                continue;
            };
            for parsed in Cookie::split_parse_encoded(text.to_owned()).flatten() {
                let name = parsed.name();
                let is_extra_auth = !self.expose_all_cookies
                    && extra_auth_names
                        .iter()
                        .any(|auth_name| auth_name.eq_ignore_ascii_case(name));
                if !is_extra_auth && self.should_expose(name) {
                    out.insert(name.to_owned(), parsed.value().to_owned());
                }
            }
        }
        out
    }
}

/// 合并三路 `Set-Cookie`（render 结果、`SsrContributor`、`__kxed_ssr_call`）到响应头。
pub fn append_set_cookies(headers: &mut HeaderMap, cookies: &[SsrSetCookie]) -> bool {
    let mut appended = false;
    for cookie in cookies {
        match cookie.to_header_value() {
            Ok(value) => {
                headers.append(SET_COOKIE, value);
                appended = true;
            }
            Err(err) => {
                tracing::warn!(target: "kxed::web_ssr", cookie = %cookie.name, error = %err, "ignored invalid Set-Cookie from SSR");
            }
        }
    }
    appended
}

/// 读到非空 `req.cookies` 时至少追加 `Vary: Cookie`；命中鉴权或写 Cookie 时强制 `Cache-Control: private, no-store`。
pub fn apply_cache_and_vary_headers(
    headers: &mut HeaderMap,
    has_exposed_cookies: bool,
    force_private_no_store: bool,
) {
    apply_cache_and_vary_headers_with_default(
        headers,
        has_exposed_cookies,
        force_private_no_store,
        None,
    );
}

/// 同 [`apply_cache_and_vary_headers`]，并在未强制 `private, no-store` 且响应尚无 `Cache-Control` 时写入匿名页默认头。
pub fn apply_cache_and_vary_headers_with_default(
    headers: &mut HeaderMap,
    has_exposed_cookies: bool,
    force_private_no_store: bool,
    anonymous_default: Option<&HeaderValue>,
) {
    if has_exposed_cookies {
        ensure_vary_cookie(headers);
    }
    if force_private_no_store {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    } else if !headers.contains_key(CACHE_CONTROL) {
        if let Some(default_value) = anonymous_default {
            headers.insert(CACHE_CONTROL, default_value.clone());
        }
    }
}

fn ensure_vary_cookie(headers: &mut HeaderMap) {
    let already_has_cookie = headers
        .get_all(VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|token| {
            let t = token.trim();
            t.eq_ignore_ascii_case("cookie") || t == "*"
        });
    if already_has_cookie {
        return;
    }
    if let Some(existing) = headers.get(VARY).and_then(|v| v.to_str().ok()) {
        let merged = if existing.trim().is_empty() {
            "Cookie".to_owned()
        } else {
            format!("{existing}, Cookie")
        };
        if let Ok(val) = HeaderValue::from_str(&merged) {
            headers.insert(VARY, val);
            return;
        }
    }
    headers.insert(VARY, HeaderValue::from_static("Cookie"));
}
