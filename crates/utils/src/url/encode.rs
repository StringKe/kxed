//! URL 各分段 RFC 3986 百分号编解码与字符合法性校验。

use crate::url::UrlError;
use percent_encoding::{
    percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS, NON_ALPHANUMERIC,
};
use std::fmt::Write as _;
use std::net::Ipv6Addr;
use std::str::FromStr;

const USERINFO_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~')
    .remove(b'!')
    .remove(b'$')
    .remove(b'&')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')')
    .remove(b'*')
    .remove(b'+')
    .remove(b',')
    .remove(b';')
    .remove(b'=');

const PATH_SEGMENT_SET: &AsciiSet = &USERINFO_SET.remove(b':').remove(b'@');

const QUERY_COMPONENT_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

const FRAGMENT_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'<')
    .add(b'>')
    .add(b'`')
    .add(b'%');

pub(crate) fn contains_control_chars(input: &str) -> bool {
    input.bytes().any(|b| b < 0x20 || b == 0x7f)
}

pub(crate) fn strip_control_chars(input: &str) -> String {
    input.chars().filter(|&c| !(c.is_ascii_control())).collect()
}

pub(crate) fn is_template_placeholder(input: &str) -> bool {
    let Some(inner) = input.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return false;
    };
    !inner.is_empty()
        && inner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) fn is_valid_scheme(scheme: &str) -> bool {
    if is_template_placeholder(scheme) {
        return true;
    }
    let mut bytes = scheme.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

pub(crate) fn normalize_scheme(scheme: &str) -> String {
    let cleaned = strip_control_chars(scheme.trim());
    if is_template_placeholder(&cleaned) {
        cleaned
    } else {
        cleaned.to_ascii_lowercase()
    }
}

pub(crate) fn is_valid_ipv6_literal(inner: &str) -> bool {
    Ipv6Addr::from_str(inner).is_ok()
}

pub(crate) fn is_valid_host(host: &str) -> bool {
    if host.is_empty()
        || contains_control_chars(host)
        || host
            .bytes()
            .any(|b| b == b' ' || matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\'))
    {
        return false;
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return is_valid_ipv6_literal(inner);
    }
    if host.contains('[') || host.contains(']') || host.contains(':') {
        return false;
    }
    let trimmed = host.trim_end_matches('.');
    if trimmed.is_empty() || trimmed.starts_with('.') || trimmed.contains("..") {
        return false;
    }
    let mut in_brace = false;
    let mut brace_len = 0usize;
    for byte in trimmed.bytes() {
        match byte {
            b'{' if !in_brace => {
                in_brace = true;
                brace_len = 0;
            }
            b'}' if in_brace && brace_len > 0 => {
                in_brace = false;
            }
            b if in_brace => {
                if !(b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
                    return false;
                }
                brace_len += 1;
            }
            b if b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_' => {}
            _ => return false,
        }
    }
    !in_brace
}

pub(crate) fn normalize_host(raw: &str) -> String {
    let cleaned = strip_control_chars(raw.trim());
    if cleaned.is_empty() {
        return String::new();
    }
    if let Some(inner) = cleaned.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        if let Ok(addr) = Ipv6Addr::from_str(inner) {
            return format!("[{addr}]");
        }
        return format!("[{}]", inner.to_ascii_lowercase());
    }
    if !cleaned.contains('[') && !cleaned.contains(']') {
        if let Ok(addr) = Ipv6Addr::from_str(&cleaned) {
            return format!("[{addr}]");
        }
    }
    let trimmed = cleaned.trim_end_matches('.');
    let mut out = String::with_capacity(trimmed.len());
    let mut in_brace = false;
    for ch in trimmed.chars() {
        match ch {
            '{' => {
                in_brace = true;
                out.push(ch);
            }
            '}' => {
                in_brace = false;
                out.push(ch);
            }
            c if in_brace => out.push(c),
            c => out.push(c.to_ascii_lowercase()),
        }
    }
    out
}

pub(crate) fn push_path_segment(out: &mut String, input: &str) {
    push_percent_encoded(out, input, PATH_SEGMENT_SET);
}

fn push_percent_encoded(out: &mut String, input: &str, set: &'static AsciiSet) {
    for chunk in utf8_percent_encode(input, set) {
        out.push_str(chunk);
    }
}

pub(crate) fn decode_percent(input: &str) -> Result<String, UrlError> {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len()
                || !bytes[i + 1].is_ascii_hexdigit()
                || !bytes[i + 2].is_ascii_hexdigit()
            {
                return Err(UrlError::InvalidEncoding(input.to_owned()));
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    percent_decode_str(input)
        .decode_utf8()
        .map(|decoded| decoded.into_owned())
        .map_err(|error| UrlError::InvalidEncoding(error.to_string()))
}

pub(crate) fn normalize_path_str(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let leading_slash = path.starts_with('/');
    let trailing_slash = path.ends_with('/') && path.len() > 1;
    let mut stack: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(&last) = stack.last() {
                    if last != ".." {
                        stack.pop();
                        continue;
                    }
                }
                if !leading_slash {
                    stack.push("..");
                }
            }
            other => stack.push(other),
        }
    }
    let mut normalized = String::with_capacity(path.len());
    if leading_slash {
        normalized.push('/');
    }
    for (idx, seg) in stack.iter().enumerate() {
        if idx > 0 {
            normalized.push('/');
        }
        normalized.push_str(seg);
    }
    if trailing_slash && !normalized.ends_with('/') {
        normalized.push('/');
    }
    normalized
}

pub(crate) const REDACTED_PASSWORD: &str = "[REDACTED]";

pub(crate) fn render_url(builder: &crate::url::UrlBuilder, redact_password: bool) -> String {
    let mut out = String::new();
    let has_authority = builder.host.is_some()
        || builder.has_credentials()
        || matches!(builder.scheme.as_deref(), Some("file"));

    if let Some(scheme) = &builder.scheme {
        out.push_str(scheme);
        out.push_str(if has_authority { "://" } else { ":" });
    } else if builder.protocol_relative || builder.host.is_some() {
        out.push_str("//");
    }

    if has_authority {
        if builder.has_credentials() {
            if let Some(user) = &builder.username {
                push_percent_encoded(&mut out, user, USERINFO_SET);
            }
            if let Some(pass) = &builder.password {
                out.push(':');
                if redact_password {
                    out.push_str(REDACTED_PASSWORD);
                } else {
                    push_percent_encoded(&mut out, pass, USERINFO_SET);
                }
            }
            out.push('@');
        }
        if let Some(host) = &builder.host {
            out.push_str(host);
        }
        if let Some(port) = builder.port {
            let is_default = builder
                .scheme
                .as_deref()
                .and_then(crate::url::default_port_for_scheme)
                == Some(port);
            if !is_default {
                let _ = write!(out, ":{port}");
            }
        }
    }

    if !builder.path.is_empty() {
        if has_authority && !builder.path.starts_with('/') {
            out.push('/');
        }
        out.push_str(&builder.path);
    }

    if !builder.query.is_empty() {
        out.push('?');
        for (idx, (k, v)) in builder.query.iter().enumerate() {
            if idx > 0 {
                out.push('&');
            }
            push_percent_encoded(&mut out, k, QUERY_COMPONENT_SET);
            out.push('=');
            push_percent_encoded(&mut out, v, QUERY_COMPONENT_SET);
        }
    }

    if let Some(hash) = &builder.hash {
        out.push('#');
        push_percent_encoded(&mut out, hash, FRAGMENT_SET);
    }

    out
}
