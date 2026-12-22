//! Redis/Valkey CI 环境变量校验与连通性预检，确保缺失连接或容器未就绪时立刻 fail-loud。

use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

pub(crate) const REQUIRED_ENV_VARS: [&str; 3] = [
    "KXED_TEST_TASK_REDIS_URL",
    "KXED_TEST_CACHE_REDIS_URL",
    "KXED_TEST_REDIS_URL",
];
const OPTIONAL_ENV_VARS: [&str; 1] = ["KXED_TEST_SESSION_REDIS_URL"];
const PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub(crate) tls: bool,
    pub(crate) has_auth: bool,
    pub(crate) host: String,
    pub(crate) port: u16,
}

/// 解析 Redis 连接环境变量：传 `--url` 时统一注入四项变量，否则严格要求三项核心变量均已设置。
pub(crate) fn resolve_env(
    url_override: Option<&str>,
    current: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>> {
    let mut resolved = BTreeMap::new();
    if let Some(url) = url_override {
        validate_redis_url("--url", url)?;
        for key in REQUIRED_ENV_VARS.into_iter().chain(OPTIONAL_ENV_VARS) {
            resolved.insert(key.to_owned(), url.to_owned());
        }
        return Ok(resolved);
    }
    let mut missing = Vec::new();
    for key in REQUIRED_ENV_VARS {
        match current
            .get(key)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        {
            Some(value) => {
                validate_redis_url(key, value)?;
                resolved.insert(key.to_owned(), value.to_owned());
            }
            None => missing.push(key),
        }
    }
    if !missing.is_empty() {
        bail!(
            "missing required Redis CI environment variable(s): {}; set them explicitly or pass `--url redis://127.0.0.1:6379/0`",
            missing.join(", ")
        );
    }
    for key in OPTIONAL_ENV_VARS {
        if let Some(value) = current
            .get(key)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        {
            validate_redis_url(key, value)?;
            resolved.insert(key.to_owned(), value.to_owned());
        }
    }
    Ok(resolved)
}

pub(crate) fn validate_redis_url(source: &str, url: &str) -> Result<Endpoint> {
    let trimmed = url.trim();
    let (tls, rest) = if let Some(rest) = trimmed.strip_prefix("redis://") {
        (false, rest)
    } else if let Some(rest) = trimmed.strip_prefix("valkey://") {
        (false, rest)
    } else if let Some(rest) = trimmed.strip_prefix("rediss://") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("valkeys://") {
        (true, rest)
    } else {
        bail!(
            "{source} must start with redis://, valkey://, rediss:// or valkeys://, got `{trimmed}`"
        );
    };
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    let (has_auth, host_port) = match authority.rsplit_once('@') {
        Some((userinfo, host_port)) => (!userinfo.is_empty(), host_port),
        None => (false, authority),
    };
    if host_port.is_empty() {
        bail!("{source} is missing a host: `{trimmed}`");
    }
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (host, tail) = bracketed
            .split_once(']')
            .with_context(|| format!("{source} has unclosed IPv6 bracket: `{trimmed}`"))?;
        let port = match tail.strip_prefix(':') {
            Some(port_str) => port_str
                .parse::<u16>()
                .with_context(|| format!("{source} has invalid port `{port_str}`"))?,
            None if tail.is_empty() => 6379,
            None => bail!("{source} has unexpected authority suffix `{tail}`"),
        };
        (host.to_owned(), port)
    } else if let Some((host, port_str)) = host_port.rsplit_once(':') {
        let port = port_str
            .parse::<u16>()
            .with_context(|| format!("{source} has invalid port `{port_str}`"))?;
        (host.to_owned(), port)
    } else {
        (host_port.to_owned(), 6379)
    };
    if host.is_empty() {
        bail!("{source} has an empty host: `{trimmed}`");
    }
    Ok(Endpoint {
        tls,
        has_auth,
        host,
        port,
    })
}

/// 按解析顺序尝试所有候选地址（例如 `localhost` 同时解析出 `::1` 与 `127.0.0.1`），任一连通即成功。
pub(crate) fn connect_any(addrs: &[SocketAddr], timeout: Duration) -> std::io::Result<TcpStream> {
    let mut last_error = None;
    for addr in addrs {
        match TcpStream::connect_timeout(addr, timeout) {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "no socket addresses")
    }))
}

pub(crate) fn preflight_redis(env: &BTreeMap<String, String>) -> Result<()> {
    let mut checked = BTreeSet::new();
    for (key, url) in env {
        let endpoint = validate_redis_url(key, url)?;
        if !checked.insert((
            endpoint.host.clone(),
            endpoint.port,
            endpoint.tls,
            endpoint.has_auth,
        )) {
            continue;
        }
        let addrs: Vec<SocketAddr> = (endpoint.host.as_str(), endpoint.port)
            .to_socket_addrs()
            .with_context(|| {
                format!(
                    "cannot resolve {key} host {}:{}",
                    endpoint.host, endpoint.port
                )
            })?
            .collect();
        if addrs.is_empty() {
            bail!("{key} resolved to no socket addresses");
        }
        let mut stream = connect_any(&addrs, PREFLIGHT_TIMEOUT).with_context(|| {
            format!(
                "Redis/Valkey preflight failed for {key} ({}:{}): cannot connect to any resolved address within {}s",
                endpoint.host,
                endpoint.port,
                PREFLIGHT_TIMEOUT.as_secs()
            )
        })?;
        if !endpoint.tls && !endpoint.has_auth {
            stream.set_read_timeout(Some(PREFLIGHT_TIMEOUT))?;
            stream.set_write_timeout(Some(PREFLIGHT_TIMEOUT))?;
            stream.write_all(b"*1\r\n$4\r\nPING\r\n")?;
            let mut reply = [0_u8; 32];
            let read = stream.read(&mut reply)?;
            let text = String::from_utf8_lossy(&reply[..read]);
            if !text.starts_with("+PONG") {
                bail!(
                    "Redis/Valkey preflight for {key} ({}:{}) expected +PONG, got {:?}",
                    endpoint.host,
                    endpoint.port,
                    text.trim()
                );
            }
        }
        println!(
            "PASS preflight {key} -> {}:{}",
            endpoint.host, endpoint.port
        );
    }
    Ok(())
}
