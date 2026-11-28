use super::FabricConfigError;
use std::net::{Ipv4Addr, Ipv6Addr};

pub(super) fn parse_seed_list(value: Option<String>) -> Result<Vec<String>, FabricConfigError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_empty() {
        return Ok(Vec::new());
    }
    value
        .split(',')
        .map(|entry| {
            let entry = entry.trim();
            validate_seed(entry)?;
            Ok(entry.to_owned())
        })
        .collect()
}

fn validate_seed(value: &str) -> Result<(), FabricConfigError> {
    let port = if let Some(bracketed) = value.strip_prefix('[') {
        let (host, port) = bracketed
            .split_once("]:")
            .ok_or_else(|| invalid_seed(value))?;
        if host.parse::<Ipv6Addr>().is_err() {
            return Err(invalid_seed(value));
        }
        port
    } else {
        let (host, port) = value.rsplit_once(':').ok_or_else(|| invalid_seed(value))?;
        if host.contains(':') || !valid_host(host) {
            return Err(invalid_seed(value));
        }
        port
    };
    match port.parse::<u16>() {
        Ok(1..=u16::MAX) => Ok(()),
        _ => Err(invalid_seed(value)),
    }
}

fn valid_host(host: &str) -> bool {
    if host.parse::<Ipv4Addr>().is_ok() {
        return true;
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && label
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && label
                    .as_bytes()
                    .last()
                    .is_some_and(u8::is_ascii_alphanumeric)
        })
}

fn invalid_seed(value: &str) -> FabricConfigError {
    FabricConfigError::Invalid(format!(
        "fabric.seeds entry {value:?} must be host:nonzero-port"
    ))
}
