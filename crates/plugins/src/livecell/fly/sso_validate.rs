use super::config::FlyAccountConfig;
use super::sso::FlySsoConfig;
use crate::session::overrides::{
    SessionLoginRedirect, SessionOverrides, canonical_host, extract_request_host, rewrite_url_host,
    validate_redirect_next,
};
use crate::session::sso_url::{is_local_only_allowed_host, valid_template_url};
use kxed_core::crypto::AppKey;
use kxed_core::http::{HeaderMap, Uri};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret};
use kxed_utils::net::strip_ipv6_brackets;
use std::net::Ipv6Addr;
use std::sync::Arc;

const MAX_COOKIE_NAME_BYTES: usize = 128;
const MAX_COOKIE_DOMAIN_BYTES: usize = 253;
const MAX_NAMESPACE_BYTES: usize = 64;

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
    valid_template_url(value)
}

pub(super) fn valid_principal_type(value: &str) -> bool {
    kxed_core::auth::PrincipalUid::new(value, "probe").is_ok()
}

pub(super) fn validate_sso_config(sso: &FlySsoConfig) -> Result<(), ConfigError> {
    if !sso.enabled {
        return Ok(());
    }
    if sso
        .cookie_name
        .as_deref()
        .is_some_and(|n| !valid_cookie_name(n))
    {
        return Err(invalid("sso.cookie_name is not a valid cookie name"));
    }
    if sso
        .normalized_cookie_domain()
        .as_deref()
        .is_some_and(|d| !valid_domain(d))
    {
        return Err(invalid("sso.cookie_domain is not a valid cookie domain"));
    }
    if sso
        .session_namespace
        .as_deref()
        .is_some_and(|ns| !valid_namespace(ns))
    {
        return Err(invalid(
            "sso.session_namespace must be 1..=64 ASCII letters, digits, '_', '-', or '.'",
        ));
    }
    if sso
        .login_url
        .as_deref()
        .is_some_and(|u| !valid_login_url(u))
    {
        return Err(invalid(
            "sso.login_url must be a local absolute path or http(s) URL (optionally with {scheme}/{host} placeholders) without userinfo or fragment",
        ));
    }
    for host in &sso.allowed_redirect_hosts {
        if !valid_allowed_host(host) {
            return Err(invalid(
                "sso.allowed_redirect_hosts entries must be valid hostnames or *.domain patterns",
            ));
        }
    }
    if let Some(key) = &sso.shared_key {
        AppKey::from_base64(key.expose_secret()).map_err(|_| {
            invalid("sso.shared_key must be valid base64 encoding at least 64 bytes (high-entropy, same format as app.key)")
        })?;
    } else if sso.stateless {
        return Err(invalid(
            "sso.stateless requires sso.shared_key (or sso.cookie_key) with at least 64 bytes base64",
        ));
    }
    if sso.stateless_ttl_secs == Some(0) {
        return Err(invalid("sso.stateless_ttl_secs must be greater than 0"));
    }
    if sso.stateless_idle_ttl_secs == Some(0) {
        return Err(invalid(
            "sso.stateless_idle_ttl_secs must be greater than 0",
        ));
    }
    if sso.stateless_max_lifetime_secs == Some(0) {
        return Err(invalid(
            "sso.stateless_max_lifetime_secs must be greater than 0",
        ));
    }
    let (idle_ttl, max_lifetime) = sso.effective_stateless_window();
    if idle_ttl > max_lifetime {
        return Err(invalid(
            "sso.stateless_idle_ttl_secs must not exceed sso.stateless_max_lifetime_secs",
        ));
    }
    if sso
        .principal_type
        .as_deref()
        .is_some_and(|pt| !valid_principal_type(pt))
    {
        return Err(invalid(
            "sso.principal_type must be a valid Cedar entity type",
        ));
    }
    Ok(())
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
    if is_local_only_allowed_host(trimmed) {
        return true;
    }
    if trimmed.contains('/') {
        return false;
    }
    if trimmed.contains(':') {
        return strip_ipv6_brackets(trimmed).parse::<Ipv6Addr>().is_ok();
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
        tracing::warn!(
            target: "kxed::livecell",
            next = %next,
            "blocking cross-host SSO redirect with host-only cookie due to missing or duplicate Host header; falling back to hub home"
        );
        return None;
    };
    let uri = Uri::try_from(next).ok()?;
    let next_host = canonical_host(uri.authority()?.host());
    if next_host == canonical_host(req_host) {
        return Some(next.to_owned());
    }
    if let Some(rewritten) = rewrite_url_host(next, req_host)
        && let Some(valid) = validate_redirect_next(
            &rewritten,
            allowed_redirect_hosts,
            excluded_routes,
            strict_origin,
        )
    {
        return Some(valid);
    }
    tracing::warn!(
        target: "kxed::livecell",
        next = %next,
        request_host = %req_host,
        "blocking cross-host SSO redirect with host-only cookie; falling back to hub home"
    );
    None
}

pub(super) fn to_session_overrides(
    sso: &FlySsoConfig,
    local_login_path: &str,
    excluded_routes: &[String],
) -> Option<SessionOverrides> {
    if !sso.enabled {
        return None;
    }
    let login_redirect = sso.login_url.as_ref().map(|url| SessionLoginRedirect {
        local_login_path: local_login_path.to_owned(),
        sso_login_url: url.clone(),
        allowed_redirect_hosts: sso.allowed_redirect_hosts.clone(),
        excluded_routes: excluded_routes.to_vec(),
        strict_origin_check: sso
            .strict_origin_check
            .as_ref()
            .map(|hook| Arc::clone(&hook.0)),
    });
    if sso.stateless {
        return Some(SessionOverrides {
            login_redirect,
            ..SessionOverrides::default()
        });
    }
    Some(SessionOverrides {
        cookie_name: sso.cookie_name.clone(),
        cookie_domain: sso.normalized_cookie_domain(),
        session_namespace: sso.session_namespace.clone(),
        shared_key: sso.shared_key.clone(),
        login_redirect,
    })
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

#[cfg(test)]
mod tests {
    use super::resolve_host_only_next;
    use kxed_core::http::header::HOST;
    use kxed_core::http::{HeaderMap, HeaderValue};

    #[test]
    fn resolve_host_only_next_fails_closed_when_host_is_missing_or_duplicate() {
        let allowed = vec!["app.example.com".to_owned()];

        let empty_headers = HeaderMap::new();
        assert_eq!(
            resolve_host_only_next(
                None,
                &allowed,
                true,
                "https://app.example.com/dashboard",
                &empty_headers,
                &[],
            ),
            None
        );

        let mut dup_headers = HeaderMap::new();
        dup_headers.append(HOST, HeaderValue::from_static("hub.example.com"));
        dup_headers.append(HOST, HeaderValue::from_static("app.example.com"));
        assert_eq!(
            resolve_host_only_next(
                None,
                &allowed,
                true,
                "https://app.example.com/dashboard",
                &dup_headers,
                &[],
            ),
            None
        );

        // 相对路径仍正常放行
        assert_eq!(
            resolve_host_only_next(None, &allowed, true, "/dashboard", &empty_headers, &[]),
            Some("/dashboard".to_owned())
        );
    }
}
