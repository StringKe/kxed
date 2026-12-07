use crate::session::config::cookie::CookieSpec;
use crate::session::layer::HttpTransform;
use axum::extract::{Request, State};
use axum::http::header::{CACHE_CONTROL, HOST, LOCATION, REFERRER_POLICY};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::Response;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_core::{RequestScheme, SecretString};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use std::sync::Arc;

const MAX_REDIRECT_BYTES: usize = 2_048;
const QUERY_VALUE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// 插件在 `declare` 阶段发布给 `SessionPlugin` 的显式 SSO 覆写。
/// `Some(overrides)` 表示代码侧显式启用并覆写，`None` 表示代码侧显式关闭（优先于 TOML）。
pub(crate) struct PublishedSessionOverrides(pub(crate) Option<SessionOverrides>);

/// Fly 账户插件在 `declare` 阶段发布的本地登录路径与排除路由，供 TOML `[fly.accounts.sso]` 构建登录跳转覆写。
#[cfg(feature = "livecell-fly")]
pub(crate) struct PublishedFlyLoginSurface {
    pub(crate) local_login_path: String,
    pub(crate) excluded_routes: Vec<String>,
}

pub(crate) fn resolve_overrides(
    probe: &ProcessLocalProbe,
    local: Option<&SessionOverrides>,
) -> PluginResult<SessionOverrides> {
    if let Some(overrides) = local {
        return Ok(overrides.clone());
    }
    if let Some(published) = probe.published::<PublishedSessionOverrides>().next() {
        return Ok(published.0.clone().unwrap_or_default());
    }
    #[cfg(feature = "livecell-fly")]
    if let Some(surface) = probe.published::<PublishedFlyLoginSurface>().next() {
        let fly = probe.config::<crate::livecell::FlyAccountConfig>()?;
        if let Some(overrides) = fly
            .sso
            .to_session_overrides(&surface.local_login_path, &surface.excluded_routes)
        {
            return Ok(overrides);
        }
    }
    Ok(SessionOverrides::default())
}

#[derive(Clone, Default)]
pub(crate) struct SessionOverrides {
    pub(crate) cookie_name: Option<String>,
    pub(crate) cookie_domain: Option<String>,
    pub(crate) session_namespace: Option<String>,
    pub(crate) shared_key: Option<SecretString>,
    pub(crate) login_redirect: Option<SessionLoginRedirect>,
}

#[derive(Clone)]
pub(crate) struct SessionLoginRedirect {
    pub(crate) local_login_path: String,
    pub(crate) sso_login_url: String,
    pub(crate) allowed_redirect_hosts: Vec<String>,
    pub(crate) excluded_routes: Vec<String>,
    pub(crate) strict_origin_check: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

impl SessionOverrides {
    pub(crate) fn apply_to_cookie(&self, mut spec: CookieSpec) -> CookieSpec {
        if let Some(name) = &self.cookie_name {
            spec.name = name.clone();
        }
        if let Some(domain) = &self.cookie_domain {
            spec.domain = Some(domain.clone());
        }
        spec
    }
}

pub(crate) fn wrap_login_redirect(
    inner: HttpTransform,
    redirect: SessionLoginRedirect,
) -> HttpTransform {
    let redirect = Arc::new(redirect);
    Box::new(move |graphs| {
        let graphs = inner(graphs);
        graphs.layer_all(axum::middleware::from_fn_with_state(
            redirect,
            rewrite_login_redirect,
        ))
    })
}

async fn rewrite_login_redirect(
    State(config): State<Arc<SessionLoginRedirect>>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers().clone();
    let request_scheme = request.extensions().get::<RequestScheme>().copied();
    let mut response = next.run(request).await;
    if response.status() != StatusCode::FOUND {
        return response;
    }
    let Some(location) = response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
    else {
        return response;
    };
    let Some(return_to) = extract_local_login_return_to(location, &config.local_login_path) else {
        return response;
    };
    let excluded: Vec<&str> = config.excluded_routes.iter().map(String::as_str).collect();
    let strict_origin = config
        .strict_origin_check
        .as_ref()
        .is_none_or(|check| check());
    let validated = return_to
        .as_deref()
        .and_then(|raw| {
            validate_redirect_next(
                raw,
                &config.allowed_redirect_hosts,
                &excluded,
                strict_origin,
            )
        })
        .map(|path| {
            expand_next_with_request_host(
                &path,
                &config.sso_login_url,
                &config.allowed_redirect_hosts,
                &headers,
                request_scheme,
                strict_origin,
            )
        });
    let target = build_sso_login_redirect(&config.sso_login_url, validated.as_deref());
    if let Ok(value) = HeaderValue::from_str(&target) {
        response.headers_mut().insert(LOCATION, value);
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
            .headers_mut()
            .insert(REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    }
    response
}

fn extract_local_login_return_to(location: &str, local_login_path: &str) -> Option<Option<String>> {
    if location == local_login_path {
        return Some(None);
    }
    let rest = location.strip_prefix(local_login_path)?.strip_prefix('?')?;
    for pair in rest.split('&') {
        if let Some(raw) = pair.strip_prefix("return_to=") {
            let decoded = percent_decode_str(raw).decode_utf8().ok()?.into_owned();
            return Some(Some(decoded));
        }
    }
    Some(None)
}

pub(crate) fn build_sso_login_redirect(login_url: &str, next: Option<&str>) -> String {
    let Some(next) = next else {
        return login_url.to_owned();
    };
    let sep = if login_url.contains('?') { '&' } else { '?' };
    format!(
        "{login_url}{sep}next={}",
        utf8_percent_encode(next, QUERY_VALUE)
    )
}

pub(crate) fn expand_next_with_request_host(
    next: &str,
    login_url: &str,
    allowed_hosts: &[String],
    headers: &HeaderMap,
    request_scheme: Option<RequestScheme>,
    strict_origin: bool,
) -> String {
    if !next.starts_with('/') || login_url.starts_with('/') {
        return next.to_owned();
    }
    let Some(host_header) = headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| {
            !value.is_empty()
                && !value
                    .bytes()
                    .any(|b| b.is_ascii_control() || b == b' ' || b == b'/' || b == b'@')
        })
    else {
        return next.to_owned();
    };
    let host_only = strip_port(host_header);
    if strict_origin && !host_allowed(host_only, allowed_hosts) {
        return next.to_owned();
    }
    let scheme = match request_scheme {
        Some(RequestScheme::Https) => "https",
        Some(RequestScheme::Http) => "http",
        None => {
            let forwarded_proto = headers
                .get("x-forwarded-proto")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(',').next())
                .map(str::trim);
            match forwarded_proto {
                Some(proto) if proto.eq_ignore_ascii_case("https") => "https",
                Some(proto) if proto.eq_ignore_ascii_case("http") => "http",
                _ if login_url.starts_with("https://") => "https",
                _ => "http",
            }
        }
    };
    format!("{scheme}://{host_header}{next}")
}

/// 校验 SSO `next` 回跳地址：放行合法站内路径（排除账户路由）或 `http`/`https` 绝对地址；
/// 当 `strict_origin == true` 时强制校验主机命中 `allowed_hosts` 白名单，防止开放重定向。
pub(crate) fn validate_redirect_next(
    raw: &str,
    allowed_hosts: &[String],
    excluded_routes: &[&str],
    strict_origin: bool,
) -> Option<String> {
    if raw.is_empty()
        || raw.len() > MAX_REDIRECT_BYTES
        || raw
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'\\')
    {
        return None;
    }
    if raw.starts_with('/') {
        let path = kxed_core::local_return_path(raw)?;
        let route = path.split('?').next().unwrap_or(path);
        let excluded = excluded_routes.iter().any(|prefix| {
            route
                .strip_prefix(*prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        return (!excluded).then(|| path.to_owned());
    }
    if !(raw.starts_with("http://") || raw.starts_with("https://")) {
        return None;
    }
    let uri = Uri::try_from(raw).ok()?;
    let scheme = uri.scheme_str()?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = uri.authority()?;
    if authority.as_str().contains('@') {
        return None;
    }
    let host = authority.host();
    if host.is_empty() || (strict_origin && !host_allowed(host, allowed_hosts)) {
        return None;
    }
    if uri.path().split('/').any(|seg| matches!(seg, "." | "..")) {
        return None;
    }
    Some(raw.to_owned())
}

pub(crate) fn host_allowed(host: &str, allowed_hosts: &[String]) -> bool {
    let host = host.to_ascii_lowercase();
    allowed_hosts.iter().any(|entry| {
        let pattern = entry.trim().to_ascii_lowercase();
        if pattern.is_empty() {
            return false;
        }
        if let Some(suffix) = pattern.strip_prefix('*') {
            suffix.starts_with('.')
                && suffix.len() > 1
                && host.ends_with(suffix)
                && host.len() > suffix.len()
        } else {
            host == pattern
        }
    })
}

fn strip_port(host_header: &str) -> &str {
    if let Some(bracketed) = host_header.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or(host_header)
    } else {
        host_header.split(':').next().unwrap_or(host_header)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_next_prefers_authoritative_request_scheme_over_spoofed_forwarded_proto() {
        let mut headers = HeaderMap::new();
        headers.insert(HOST, HeaderValue::from_static("192.168.1.10:3000"));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        let http_next = expand_next_with_request_host(
            "/dashboard",
            "https://sso.example.com/login",
            &[],
            &headers,
            Some(RequestScheme::Http),
            false,
        );
        assert_eq!(http_next, "http://192.168.1.10:3000/dashboard");

        headers.insert("x-forwarded-proto", HeaderValue::from_static("http"));
        let https_next = expand_next_with_request_host(
            "/dashboard",
            "http://sso.example.com/login",
            &[],
            &headers,
            Some(RequestScheme::Https),
            false,
        );
        assert_eq!(https_next, "https://192.168.1.10:3000/dashboard");
    }
}
