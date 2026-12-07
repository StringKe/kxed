//! RFC 3986 全协议 URL 解析实现。

use crate::url::builder::UrlBuilder;
use crate::url::encode::{
    contains_control_chars, decode_percent, is_valid_host, is_valid_scheme, normalize_host,
    normalize_scheme,
};
use crate::url::UrlError;
use std::net::Ipv6Addr;
use std::str::FromStr;

pub(crate) fn parse_url(raw: &str) -> Result<UrlBuilder, UrlError> {
    if contains_control_chars(raw) {
        return Err(UrlError::ControlChar);
    }
    let input = raw.trim();
    if input.is_empty() {
        return Err(UrlError::EmptyInput);
    }

    let (before_hash, hash) = match input.split_once('#') {
        Some((head, frag)) => (head, Some(decode_percent(frag)?)),
        None => (input, None),
    };

    let (before_query, query) = match before_hash.split_once('?') {
        Some((head, q)) => (head, parse_query(q)?),
        None => (before_hash, Vec::new()),
    };

    let mut builder = UrlBuilder {
        query,
        hash,
        ..UrlBuilder::new()
    };

    if let Some(rest) = before_query.strip_prefix("//") {
        builder.protocol_relative = true;
        parse_authority_and_path(rest, false, &mut builder)?;
        return Ok(builder);
    }

    if let Some((scheme_raw, rest)) = split_scheme_authority(before_query) {
        if !is_valid_scheme(scheme_raw) {
            return Err(UrlError::InvalidScheme(scheme_raw.to_owned()));
        }
        let scheme = normalize_scheme(scheme_raw);
        let allow_empty_host = scheme == "file";
        builder.scheme = Some(scheme);
        parse_authority_and_path(rest, allow_empty_host, &mut builder)?;
        return Ok(builder);
    }

    if let Some((scheme_raw, opaque_path)) = split_opaque_scheme(before_query)? {
        builder.scheme = Some(normalize_scheme(scheme_raw));
        builder.path = opaque_path.to_owned();
        return Ok(builder);
    }

    builder.path = before_query.to_owned();
    Ok(builder)
}

fn split_scheme_authority(input: &str) -> Option<(&str, &str)> {
    let idx = input.find("://")?;
    let prefix = &input[..idx];
    if prefix.contains('/') {
        return None;
    }
    Some((prefix, &input[idx + 3..]))
}

fn split_opaque_scheme(input: &str) -> Result<Option<(&str, &str)>, UrlError> {
    if input.is_empty() || input.starts_with('/') || input.starts_with('.') {
        return Ok(None);
    }
    let Some(colon) = input.find(':') else {
        return Ok(None);
    };
    if input[..colon].contains('/') {
        return Ok(None);
    }
    let scheme_raw = &input[..colon];
    if !is_valid_scheme(scheme_raw) {
        return Err(UrlError::InvalidScheme(scheme_raw.to_owned()));
    }
    Ok(Some((scheme_raw, &input[colon + 1..])))
}

fn parse_authority_and_path(
    rest: &str,
    allow_empty_host: bool,
    builder: &mut UrlBuilder,
) -> Result<(), UrlError> {
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    builder.path = path.to_owned();

    if authority.is_empty() {
        if allow_empty_host {
            return Ok(());
        }
        return Err(UrlError::MissingHost);
    }

    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((user, hp)) => (Some(user), hp),
        None => (None, authority),
    };

    if let Some(user_part) = userinfo {
        match user_part.split_once(':') {
            Some((u, p)) => {
                if !u.is_empty() {
                    builder.username = Some(decode_percent(u)?);
                }
                builder.password = Some(decode_percent(p)?);
            }
            None => {
                if !user_part.is_empty() {
                    builder.username = Some(decode_percent(user_part)?);
                }
            }
        }
    }

    let (host, port) = parse_host_port(hostport)?;
    builder.host = Some(host);
    builder.port = port;
    Ok(())
}

pub(crate) fn parse_host_port(hostport: &str) -> Result<(String, Option<u16>), UrlError> {
    if hostport.is_empty() {
        return Err(UrlError::MissingHost);
    }

    if let Some(rest) = hostport.strip_prefix('[') {
        let Some((addr_str, tail)) = rest.split_once(']') else {
            return Err(UrlError::InvalidHost(hostport.to_owned()));
        };
        let Ok(addr) = Ipv6Addr::from_str(addr_str) else {
            return Err(UrlError::InvalidHost(hostport.to_owned()));
        };
        let host = format!("[{addr}]");
        if tail.is_empty() {
            return Ok((host, None));
        }
        let Some(port_str) = tail.strip_prefix(':') else {
            return Err(UrlError::InvalidHost(hostport.to_owned()));
        };
        return Ok((host, Some(parse_port(port_str)?)));
    }

    let (host_raw, port) = match hostport.rsplit_once(':') {
        Some((left, right)) if !left.contains(':') => (left, Some(parse_port(right)?)),
        Some(_) => return Err(UrlError::InvalidHost(hostport.to_owned())),
        None => (hostport, None),
    };

    if !is_valid_host(host_raw) {
        return Err(UrlError::InvalidHost(host_raw.to_owned()));
    }
    Ok((normalize_host(host_raw), port))
}

fn parse_port(raw: &str) -> Result<u16, UrlError> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(UrlError::InvalidPort(raw.to_owned()));
    }
    raw.parse::<u16>()
        .map_err(|_| UrlError::InvalidPort(raw.to_owned()))
}

fn parse_query(raw: &str) -> Result<Vec<(String, String)>, UrlError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let mut pairs = Vec::new();
    for part in raw.split('&') {
        if part.is_empty() {
            continue;
        }
        let (k, v) = match part.split_once('=') {
            Some((key, val)) => (decode_percent(key)?, decode_percent(val)?),
            None => (decode_percent(part)?, String::new()),
        };
        pairs.push((k, v));
    }
    Ok(pairs)
}
