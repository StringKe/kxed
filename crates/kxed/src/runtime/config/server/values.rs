use super::super::limits::MAX_UDP_IDLE_TIMEOUT_LIMIT;
use super::{config_error, ConfigError, ConfigSection, ServerSection};
use std::net::SocketAddr;
use std::time::Duration;

pub(super) fn bounded_count(key: &str, value: usize, max: usize) -> Result<usize, ConfigError> {
    if (1..=max).contains(&value) {
        Ok(value)
    } else {
        Err(config_error(
            ServerSection::NAMESPACE,
            format!("{key} must be in 1..={max}"),
        ))
    }
}

pub(super) fn bounded_duration(
    key: &str,
    value: Duration,
    min: Duration,
    max: Duration,
) -> Result<Duration, ConfigError> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(config_error(
            ServerSection::NAMESPACE,
            format!("{key} must be between {min:?} and {max:?}"),
        ))
    }
}

/// 错误只给出下标，不回显配置值。
pub(super) fn exempt_sources(values: &[String]) -> Result<Vec<ipnet::IpNet>, ConfigError> {
    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let value = value.trim();
            value
                .parse::<ipnet::IpNet>()
                .or_else(|_| value.parse::<std::net::IpAddr>().map(ipnet::IpNet::from))
                .map_err(|_| {
                    config_error(
                        ServerSection::NAMESPACE,
                        format!(
                            "connections.exempt_sources[{index}] must be an IP address or CIDR network"
                        ),
                    )
                })
        })
        .collect()
}

pub(super) fn config_addr(path: &str, value: &str) -> Result<SocketAddr, ConfigError> {
    value
        .parse::<SocketAddr>()
        .map_err(|error| ConfigError::Value {
            path: path.into(),
            message: error.to_string(),
        })
}

pub(super) fn optional_config_addr(
    path: &str,
    value: Option<&str>,
) -> Result<Option<SocketAddr>, ConfigError> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(|value| config_addr(path, value))
        .transpose()
}

/// 零关闭统计；非零时不低于 1ms、不超过 60s，过小的阈值会把每次正常 poll 都记成慢。
pub(super) fn slow_poll_threshold(value: Duration) -> Result<Duration, ConfigError> {
    if value.is_zero() {
        return Ok(value);
    }
    bounded_duration(
        "slow_poll_threshold",
        value,
        Duration::from_millis(1),
        Duration::from_secs(60),
    )
}

pub(crate) fn validate_udp_idle_timeout(timeout: Duration) -> Result<Duration, ConfigError> {
    if timeout.is_zero() || timeout > MAX_UDP_IDLE_TIMEOUT_LIMIT {
        Err(config_error(
            ServerSection::NAMESPACE,
            format!("udp.idle_timeout must be positive and at most {MAX_UDP_IDLE_TIMEOUT_LIMIT:?}"),
        ))
    } else {
        Ok(timeout)
    }
}
