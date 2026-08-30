use super::{invalid, RuntimeError};

pub(super) fn is_content_addressed_asset(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("assets/") else {
        return false;
    };
    let Some((hash, path)) = rest.split_once('/') else {
        return false;
    };
    hash.len() == 16
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && !path.is_empty()
        && !path
            .chars()
            .any(|character| matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
}

pub(super) fn validate_http_url(url: &str, field: &'static str) -> Result<(), RuntimeError> {
    if url.chars().any(char::is_control) {
        return invalid(field);
    }
    if let Some(authority) = url.strip_prefix("//") {
        return validate_authority(authority, field);
    }
    let Some(colon) = explicit_scheme_end(url) else {
        return Ok(());
    };
    let scheme = &url[..colon];
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return invalid(field);
    }
    let Some(authority) = url[colon + 1..].strip_prefix("//") else {
        return invalid(field);
    };
    validate_authority(authority, field)
}

fn explicit_scheme_end(url: &str) -> Option<usize> {
    let colon = url.find(':')?;
    if colon == 0
        || url[..colon]
            .bytes()
            .any(|byte| matches!(byte, b'/' | b'?' | b'#'))
    {
        return None;
    }
    let mut bytes = url[..colon].bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic())
        .then_some(())?;
    bytes
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        .then_some(colon)
}

fn validate_authority(url: &str, field: &'static str) -> Result<(), RuntimeError> {
    let authority = url.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.bytes().any(|byte| byte.is_ascii_whitespace()) {
        return invalid(field);
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host_port.starts_with('[') {
        let Some(close) = host_port.find(']') else {
            return invalid(field);
        };
        if close == 1 || !valid_port_suffix(&host_port[close + 1..]) {
            return invalid(field);
        }
        return Ok(());
    }
    if host_port.is_empty()
        || host_port.bytes().any(|byte| matches!(byte, b'[' | b']'))
        || host_port.matches(':').count() > 1
    {
        return invalid(field);
    }
    let (host, port) = host_port.rsplit_once(':').unwrap_or((host_port, ""));
    if host.is_empty() || (!port.is_empty() && !port.bytes().all(|byte| byte.is_ascii_digit())) {
        return invalid(field);
    }
    Ok(())
}

fn valid_port_suffix(suffix: &str) -> bool {
    suffix.is_empty()
        || suffix
            .strip_prefix(':')
            .is_some_and(|port| port.bytes().all(|byte| byte.is_ascii_digit()))
}
