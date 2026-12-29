use super::ClosureCtx;
use serde_json::Value;

pub(super) fn is_http_url(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return false;
    }
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return false;
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host_port.is_empty() {
        return false;
    }
    if let Some(ipv6_rest) = host_port.strip_prefix('[') {
        let Some((addr, after_bracket)) = ipv6_rest.split_once(']') else {
            return false;
        };
        if addr.is_empty() {
            return false;
        }
        return match after_bracket {
            "" => true,
            port_part => port_part.strip_prefix(':').is_some_and(is_valid_port),
        };
    }
    match host_port.rsplit_once(':') {
        Some((host, port)) => !host.is_empty() && is_valid_port(port),
        None => true,
    }
}

fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|value| value > 0)
}

pub(super) fn is_domain(text: &str) -> bool {
    if text.is_empty() || text.len() > 253 || !text.is_ascii() {
        return false;
    }
    if !text.contains('.') {
        return false;
    }
    let mut last_label = "";
    for label in text.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return false;
        }
        last_label = label;
    }
    last_label.len() >= 2 && !last_label.bytes().all(|byte| byte.is_ascii_digit())
}

pub(super) fn is_json_object(value: Option<&Value>, text: &str) -> bool {
    match value {
        Some(Value::Object(_)) => true,
        Some(Value::String(raw)) => {
            serde_json::from_str::<Value>(raw.trim()).is_ok_and(|parsed| parsed.is_object())
        }
        Some(_) => false,
        None => serde_json::from_str::<Value>(text.trim()).is_ok_and(|parsed| parsed.is_object()),
    }
}

pub(super) fn is_minor_money_in_range(
    value: Option<&Value>,
    text: &str,
    min: i64,
    max: i64,
) -> bool {
    let parsed = match value {
        Some(Value::Number(number)) => number.as_i64(),
        Some(Value::String(raw)) => raw.trim().parse::<i64>().ok(),
        Some(_) => None,
        None => text.trim().parse::<i64>().ok(),
    };
    parsed.is_some_and(|amount| amount >= min && amount <= max)
}

pub(super) fn localized_rule_message(
    ctx: &ClosureCtx<'_>,
    key: &str,
    zh: &str,
    hi: &str,
    en: &str,
) -> String {
    if crate::sdui::i18n::builtin().defines(key) {
        return ctx.sdui(key);
    }
    let tag = ctx.locale().to_string();
    let lower = tag.to_ascii_lowercase();
    if lower.starts_with("zh") {
        zh.to_owned()
    } else if lower.starts_with("hi") {
        hi.to_owned()
    } else {
        en.to_owned()
    }
}
