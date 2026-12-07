use super::config::FlyAccountConfig;
use crate::session::overrides::{
    extract_request_host, normalize_host, rewrite_url_host, validate_redirect_next,
};
use crate::session::sso_url::{is_local_only_allowed_host, parse_cidr};
use axum::http::{HeaderMap, Uri};
use kxed_core::{ConfigError, ConfigSection};
use std::net::Ipv6Addr;

const MAX_COOKIE_NAME_BYTES: usize = 128;
const MAX_COOKIE_DOMAIN_BYTES: usize = 253;
const MAX_NAMESPACE_BYTES: usize = 64;
const MAX_LOGIN_URL_BYTES: usize = 1_024;

pub(super) fn invalid(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: FlyAccountConfig::NAMESPACE,
        message: message.to_owned(),
    }
}

pub(super) fn valid_cookie_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_COOKIE_NAME_BYTES
        && value
            .bytes()
            .all(|b| b > 0x20 && b < 0x7f && !b"()<>@,;:\\\"/[]?={}".contains(&b))
}

pub(super) fn valid_domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_COOKIE_DOMAIN_BYTES
        && !value.starts_with('.')
        && !value.ends_with('.')
        && value.split('.').all(valid_domain_label)
}

fn valid_domain_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && label
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && label
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub(super) fn valid_namespace(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_NAMESPACE_BYTES
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub(super) fn valid_login_url(value: &str) -> bool {
    if value.is_empty()
        || value.len() > MAX_LOGIN_URL_BYTES
        || value
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'\\' || b == b'#')
    {
        return false;
    }
    if value.starts_with('/') {
        return !value.starts_with("//") && !value.contains('{') && !value.contains('}');
    }
    let Some(rest) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
        .or_else(|| value.strip_prefix("{scheme}://"))
    else {
        return false;
    };
    let split_at = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(split_at);
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let normalized_authority = if authority.contains('{') || authority.contains('}') {
        if authority == "{host}" {
            "host.invalid".to_owned()
        } else if let Some(port_part) = authority.strip_prefix("{host}:") {
            if port_part.parse::<u16>().is_err() {
                return false;
            }
            format!("host.invalid:{port_part}")
        } else {
            return false;
        }
    } else {
        authority.to_owned()
    };
    let probe = format!("http://{normalized_authority}{suffix}");
    if probe.contains('{') || probe.contains('}') {
        return false;
    }
    let Ok(uri) = Uri::try_from(probe.as_str()) else {
        return false;
    };
    let Some(parsed_authority) = uri.authority() else {
        return false;
    };
    !parsed_authority.as_str().contains('@') && !parsed_authority.host().is_empty()
}

pub(super) fn valid_allowed_host(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_COOKIE_DOMAIN_BYTES
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'@')
    {
        return false;
    }
    if trimmed.eq_ignore_ascii_case("private") || parse_cidr(trimmed).is_some() {
        return true;
    }
    if trimmed.contains('/') {
        return false;
    }
    if trimmed.contains(':') {
        let bare = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(trimmed);
        return bare.parse::<Ipv6Addr>().is_ok();
    }
    if let Some(rest) = trimmed.strip_prefix("*.") {
        return valid_domain(rest);
    }
    valid_domain(trimmed)
}

/// 安全门禁：`allowed_redirect_hosts` 中的 `"private"` 与 CIDR 规则仅允许在 `KXED_ENV=local` 下启用。
pub(super) fn check_local_only_allowed_hosts(
    enabled: bool,
    allowed_redirect_hosts: &[String],
    environment: &str,
) -> Result<(), ConfigError> {
    if !enabled || environment == "local" {
        return Ok(());
    }
    if let Some(entry) = allowed_redirect_hosts
        .iter()
        .find(|entry| is_local_only_allowed_host(entry))
    {
        return Err(invalid(&format!(
            "sso.allowed_redirect_hosts entry `{}` (private/CIDR rule) is only allowed when KXED_ENV=local (current environment: `{environment}`)",
            entry.trim()
        )));
    }
    Ok(())
}

/// 当 `cookie_domain` 为空（host-only Cookie）且 `next` 为异 Host 绝对地址时，
/// 优先将 `next` 改写为当前请求同 Host（保留原端口与路径）并复验 `validate_redirect_next`，
/// 不可改写时记录警告并返回 `None` 由调用方降级到本 Hub 默认落点，彻底阻断重定向死循环。
pub(super) fn resolve_host_only_next(
    cookie_domain: Option<&str>,
    allowed_redirect_hosts: &[String],
    strict_origin: bool,
    next: &str,
    headers: &HeaderMap,
    excluded_routes: &[&str],
) -> Option<String> {
    if cookie_domain.is_some() || next.starts_with('/') {
        return Some(next.to_owned());
    }
    let Some(req_host) = extract_request_host(headers) else {
        return Some(next.to_owned());
    };
    let uri = Uri::try_from(next).ok()?;
    let next_host = normalize_host(uri.authority()?.host());
    if next_host.eq_ignore_ascii_case(req_host) {
        return Some(next.to_owned());
    }
    if let Some(rewritten) = rewrite_url_host(next, req_host) {
        if let Some(valid) = validate_redirect_next(
            &rewritten,
            allowed_redirect_hosts,
            excluded_routes,
            strict_origin,
        ) {
            return Some(valid);
        }
    }
    tracing::warn!(
        target: "kxed::livecell",
        next = %next,
        request_host = %req_host,
        "blocking cross-host SSO redirect with host-only cookie; falling back to hub home"
    );
    None
}

/// 若启用了 Fly SSO 且既未开启无状态 Cookie 模式也未使用共享 Redis 会话，返回面向运维的切换提示。
pub(crate) fn diagnose_topology(
    sso: &super::sso::FlySsoConfig,
    uses_shared_redis: bool,
    session_backend: crate::session::SessionBackendKind,
) -> Option<&'static str> {
    if !sso.enabled
        || sso.stateless
        || uses_shared_redis
        || session_backend == crate::session::SessionBackendKind::Redis
    {
        return None;
    }
    Some(
        "Fly SSO is enabled without stateless cookies or shared Redis sessions, which requires all apps to share the same SeaORM database; for independent business databases, enable FlySsoConfig::with_stateless(true).with_cookie_key(...) (or [fly.accounts.sso] stateless = true) or switch to shared Redis/Valkey via FlyDatabaseAccountPlugin::with_redis_sessions() / auth.backend = \"redis\"",
    )
}
