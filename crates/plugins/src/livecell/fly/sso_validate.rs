use super::config::FlyAccountConfig;
use axum::http::Uri;
use kxed_core::{ConfigError, ConfigSection};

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
        return !value.starts_with("//");
    }
    if !(value.starts_with("http://") || value.starts_with("https://")) {
        return false;
    }
    let Ok(uri) = Uri::try_from(value) else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    !authority.as_str().contains('@') && !authority.host().is_empty()
}

pub(super) fn valid_allowed_host(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_COOKIE_DOMAIN_BYTES
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'/' || b == b'@' || b == b':')
    {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix("*.") {
        return valid_domain(rest);
    }
    valid_domain(trimmed)
}
