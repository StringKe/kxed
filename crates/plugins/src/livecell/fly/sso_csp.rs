//! Fly SSO 跨子域/跨端口 `form-action` CSP 自动放行。
//! 从已启用的 `FlySsoConfig` 提取合法的 `login_url` origin 与 `allowed_redirect_hosts`，
//! 仅扩展 `form-action` 指令并拒绝任意通配域，避免业务手写底层中间件替换 CSP 头。

use super::sso::{FlySsoConfig, valid_allowed_host};
use crate::livecell::http::AdminHosts;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::header::CONTENT_SECURITY_POLICY;
use axum::http::{HeaderValue, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::{PluginError, PluginResult};
use std::sync::Arc;
use tower_http::set_header::SetResponseHeaderLayer;

const UNSAFE_FORM_SOURCES: [&str; 6] = ["*", "http:", "https:", "data:", "blob:", "javascript:"];

/// 从 `FlySsoConfig` 提取可安全放行到 CSP `form-action` 的来源列表。
pub(crate) fn form_action_origins(sso: &FlySsoConfig) -> Vec<String> {
    if !sso.enabled {
        return Vec::new();
    }
    let mut origins = Vec::new();
    if let Some(url) = sso.login_url.as_deref() {
        if let Some(origin) = origin_of_url(url) {
            push_unique_ci(&mut origins, origin);
        }
    }
    for host in &sso.allowed_redirect_hosts {
        let normalized = host.trim().to_ascii_lowercase();
        if crate::session::sso_url::is_local_only_allowed_host(&normalized) {
            continue;
        }
        if valid_allowed_host(&normalized) {
            let source = if normalized.contains(':') && !normalized.starts_with('[') {
                format!("[{normalized}]:*")
            } else {
                format!("{normalized}:*")
            };
            if is_safe_form_action_source(&source) {
                push_unique_ci(&mut origins, source);
            }
        }
    }
    origins
}

/// 将允许的 SSO 来源追加到 CSP 策略的第一个 `form-action` 指令中；
/// 不会放开任意域，也不会改动其余指令。
pub(crate) fn extend_form_action(policy: &str, origins: &[String]) -> String {
    let safe_origins: Vec<&str> = origins
        .iter()
        .map(String::as_str)
        .filter(|source| is_safe_form_action_source(source))
        .collect();
    if safe_origins.is_empty() {
        return policy.to_owned();
    }
    let mut updated = false;
    let mut directives = Vec::new();
    for raw in policy.split(';') {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or("");
        if !updated && name.eq_ignore_ascii_case("form-action") {
            let existing = parts.next().unwrap_or("").trim();
            let mut sources: Vec<String> = existing
                .split_whitespace()
                .filter(|token| !token.eq_ignore_ascii_case("'none'"))
                .map(str::to_owned)
                .collect();
            for origin in &safe_origins {
                push_unique_ci(&mut sources, (*origin).to_owned());
            }
            directives.push(format!("form-action {}", sources.join(" ")));
            updated = true;
        } else {
            directives.push(trimmed.to_owned());
        }
    }
    if updated {
        directives.join("; ")
    } else {
        policy.to_owned()
    }
}

/// 构造带 SSO `form-action` 放行的 Fly 账户路由 CSP 层。
pub(crate) fn csp_layer(
    section: &crate::livecell::LivecellConfig,
    sso: &FlySsoConfig,
) -> PluginResult<SetResponseHeaderLayer<HeaderValue>> {
    let policy = extend_form_action(section.content_security_policy(), &form_action_origins(sso));
    let value = HeaderValue::from_str(&policy).map_err(PluginError::config)?;
    Ok(SetResponseHeaderLayer::if_not_present(
        CONTENT_SECURITY_POLICY,
        value,
    ))
}

/// 静态可知的来源与按请求展开的登录地址来源。
struct FormActionSources {
    fixed: Vec<String>,
    templated_login: Option<FlySsoConfig>,
    admin_hosts: AdminHosts,
}

/// 当 SSO 存在跨站/跨端口来源时，自动扩展主路由上 Livecell / Fly 面板响应的 `form-action` CSP 指令。
/// `login_url` 含 `{host}`/`{scheme}` 时启动期解不出 origin，改为按请求展开，与跳转用同一份展开结果。
pub(crate) fn apply_form_action_middleware(
    router: Router,
    sso: &FlySsoConfig,
    admin_hosts: AdminHosts,
) -> Router {
    let fixed = form_action_origins(sso);
    let templated_login = (sso.enabled
        && sso
            .login_url
            .as_deref()
            .is_some_and(|url| url.contains('{')))
    .then(|| sso.clone());
    if fixed.is_empty() && templated_login.is_none() {
        return router;
    }
    router.layer(axum::middleware::from_fn_with_state(
        Arc::new(FormActionSources {
            fixed,
            templated_login,
            admin_hosts,
        }),
        rewrite_form_action_csp,
    ))
}

async fn rewrite_form_action_csp(
    State(sources): State<Arc<FormActionSources>>,
    request: Request,
    next: Next,
) -> Response {
    if !sources.admin_hosts.allows(&request) {
        return next.run(request).await;
    }
    let mut origins = sources.fixed.clone();
    if let Some(sso) = &sources.templated_login {
        let scheme = request
            .extensions()
            .get::<kxed_core::RequestScheme>()
            .copied();
        if let Some(origin) = sso
            .resolve_login_url(request.headers(), scheme)
            .and_then(|url| origin_of_url(&url))
        {
            push_unique_ci(&mut origins, origin);
        }
    }
    if origins.is_empty() {
        return next.run(request).await;
    }
    let mut response = next.run(request).await;
    let Some(policy) = response
        .headers()
        .get(CONTENT_SECURITY_POLICY)
        .and_then(|value| value.to_str().ok())
    else {
        return response;
    };
    let updated = extend_form_action(policy, &origins);
    if updated != policy {
        if let Ok(value) = HeaderValue::from_str(&updated) {
            response
                .headers_mut()
                .insert(CONTENT_SECURITY_POLICY, value);
        }
    }
    response
}

/// 只在后台主机上放行 Fly 账户路由；其他主机上的 `/account/*` 返回 404，不跳 SSO、不发 Cookie。
pub(crate) fn scope_to_admin_hosts(router: Router, admin_hosts: AdminHosts) -> Router {
    if admin_hosts.is_global() {
        return router;
    }
    router.layer(axum::middleware::from_fn_with_state(
        admin_hosts,
        reject_non_admin_host,
    ))
}

async fn reject_non_admin_host(
    State(admin_hosts): State<AdminHosts>,
    request: Request,
    next: Next,
) -> Response {
    if admin_hosts.allows(&request) {
        next.run(request).await
    } else {
        kxed_core::AppErr::not_found().into_response()
    }
}

fn origin_of_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return None;
    }
    let uri = Uri::try_from(trimmed).ok()?;
    let scheme = uri.scheme_str()?.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = uri.authority()?;
    if authority.as_str().contains('@') {
        return None;
    }
    let host = authority.host().to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let origin = match authority.port_u16() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    };
    is_safe_form_action_source(&origin).then_some(origin)
}

fn is_safe_form_action_source(source: &str) -> bool {
    if source.is_empty()
        || source
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace() || b == b';' || b == b',')
    {
        return false;
    }
    let lower = source.to_ascii_lowercase();
    if UNSAFE_FORM_SOURCES.contains(&lower.as_str()) {
        return false;
    }
    let rest = lower.split_once("://").map_or(lower.as_str(), |(_, r)| r);
    rest.split([':', '/']).next() != Some("*")
}

fn push_unique_ci(entries: &mut Vec<String>, candidate: String) {
    if !entries
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&candidate))
    {
        entries.push(candidate);
    }
}
