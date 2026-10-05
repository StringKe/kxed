mod compression;
mod h2;
mod http;
mod listeners;
mod tls;

#[cfg(feature = "compression")]
pub(crate) use compression::CompressionLevel;
pub(crate) use compression::CompressionSettings;
pub(crate) use h2::H2Settings;
pub(crate) use listeners::{validate_name as validate_listener_name, ListenerBinds};
pub(crate) use tls::TlsSettings;

use super::limits::{
    TransportLimits, DEFAULT_CONNECTIONS, DEFAULT_CONNECTIONS_PER_SOURCE, DEFAULT_DISPATCH_TIMEOUT,
    DEFAULT_UDP_BINDINGS, DEFAULT_WEBSOCKET_READ_IDLE, MAX_CONNECTION_LIMIT, MAX_HTTP_BODY_LIMIT,
    MAX_HTTP_IN_FLIGHT_LIMIT, MAX_UDP_BINDING_LIMIT, MAX_UDP_IDLE_TIMEOUT_LIMIT,
};
use super::tasks::TasksSection;
use super::{config_error, ConfigError, ConfigSection, EnabledSection};
use http::HttpListenerSection;
use listeners::NamedBindSection;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

#[derive(Clone)]
pub(crate) struct ServerBindings {
    pub(crate) http: SocketAddr,
    pub(crate) websocket: Option<SocketAddr>,
    pub(crate) tcp: ListenerBinds,
    pub(crate) udp: ListenerBinds,
    pub(crate) management: Option<SocketAddr>,
    pub(crate) limits: TransportLimits,
    pub(crate) serve: HttpServeConfig,
}

/// 监听器的协议与暴露选项，经 assembly 交给 transport。
#[derive(Clone, Default)]
pub(crate) struct HttpServeConfig {
    pub(crate) allow_without_security: bool,
    pub(crate) tls: Option<TlsSettings>,
    pub(crate) h2: Option<H2Settings>,
    pub(crate) compression: Option<CompressionSettings>,
    /// 来自独立的 `static_files` namespace，由 `RuntimeConfig` 读取后填入。
    pub(crate) static_mounts: Vec<super::static_files::StaticMount>,
}

#[derive(serde::Deserialize)]
pub(crate) struct ServerSection {
    #[serde(rename = "public")]
    public: EnabledSection,
    http: HttpListenerSection,
    #[serde(default)]
    websocket: WebSocketListenerSection,
    tcp: TcpListenerSection,
    udp: UdpListenerSection,
    connections: ConnectionsSection,
    #[serde(default)]
    management: OptionalListenerSection,
    tls: tls::TlsSection,
}

#[derive(serde::Deserialize)]
struct TcpListenerSection {
    bind: String,
    #[serde(default)]
    listeners: BTreeMap<String, NamedBindSection>,
    #[serde(with = "humantime_serde")]
    first_frame_timeout: Duration,
    #[serde(with = "humantime_serde")]
    read_idle_timeout: Duration,
}

#[derive(serde::Deserialize)]
struct UdpListenerSection {
    bind: String,
    #[serde(default)]
    listeners: BTreeMap<String, NamedBindSection>,
    #[serde(with = "humantime_serde")]
    idle_timeout: Duration,
    max_bindings: usize,
}

#[derive(serde::Deserialize)]
struct ConnectionsSection {
    max: usize,
    /// 未配置时取默认值与 `max` 中较小者，只调小 `max` 的部署不必同时改它。
    max_per_source: Option<usize>,
    exempt_sources: Vec<String>,
}

#[derive(Default, serde::Deserialize)]
struct WebSocketListenerSection {
    bind: Option<String>,
    #[serde(default, with = "humantime_serde")]
    read_idle_timeout: Option<Duration>,
}

#[derive(Default, serde::Deserialize)]
struct OptionalListenerSection {
    bind: Option<String>,
}

impl ConfigSection for ServerSection {
    const NAMESPACE: &'static str = "server";

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "public": { "enabled": true },
            "http": http::defaults(),
            "websocket": { "bind": null, "read_idle_timeout": "60s" },
            "tcp": {
                "bind": "127.0.0.1:9443",
                "listeners": {},
                "first_frame_timeout": "10s",
                "read_idle_timeout": "5m"
            },
            "udp": {
                "bind": "127.0.0.1:9444",
                "listeners": {},
                "idle_timeout": "30s",
                "max_bindings": DEFAULT_UDP_BINDINGS
            },
            "connections": {
                "max": DEFAULT_CONNECTIONS,
                "max_per_source": null,
                "exempt_sources": ["127.0.0.0/8", "::1/128"]
            },
            "management": { "bind": null },
            "tls": tls::defaults()
        })
    }

    fn validate(&self) -> std::result::Result<(), ConfigError> {
        ServerBindings::try_from(self).map(|_| ())
    }
}

impl TryFrom<&ServerSection> for ServerBindings {
    type Error = ConfigError;

    fn try_from(config: &ServerSection) -> std::result::Result<Self, Self::Error> {
        let http_max_in_flight = bounded_count(
            "http.max_in_flight",
            config.http.max_in_flight,
            MAX_HTTP_IN_FLIGHT_LIMIT,
        )?;
        let connections_max = bounded_count(
            "connections.max",
            config.connections.max,
            MAX_CONNECTION_LIMIT,
        )?;
        let limits = TransportLimits {
            http_max_in_flight,
            http_timeouts: config.http.timeouts()?,
            http_max_body_bytes: bounded_count(
                "http.max_body_bytes",
                config.http.max_body_bytes,
                MAX_HTTP_BODY_LIMIT,
            )?,
            connections_max,
            connections_per_source: bounded_count(
                "connections.max_per_source",
                config
                    .connections
                    .max_per_source
                    .unwrap_or(DEFAULT_CONNECTIONS_PER_SOURCE.min(connections_max)),
                connections_max,
            )?,
            exempt_sources: exempt_sources(&config.connections.exempt_sources)?,
            tcp_first_frame_timeout: bounded_duration(
                "tcp.first_frame_timeout",
                config.tcp.first_frame_timeout,
                Duration::from_millis(100),
                Duration::from_secs(10 * 60),
            )?,
            tcp_read_idle_timeout: bounded_duration(
                "tcp.read_idle_timeout",
                config.tcp.read_idle_timeout,
                Duration::from_secs(1),
                Duration::from_secs(24 * 60 * 60),
            )?,
            websocket_read_idle_timeout: bounded_duration(
                "websocket.read_idle_timeout",
                config
                    .websocket
                    .read_idle_timeout
                    .unwrap_or(DEFAULT_WEBSOCKET_READ_IDLE),
                Duration::from_secs(1),
                Duration::from_secs(24 * 60 * 60),
            )?,
            udp_idle_timeout: validate_udp_idle_timeout(config.udp.idle_timeout)?,
            udp_max_bindings: bounded_count(
                "udp.max_bindings",
                config.udp.max_bindings,
                MAX_UDP_BINDING_LIMIT,
            )?,
            dispatch_timeout: DEFAULT_DISPATCH_TIMEOUT,
            dispatch_expected_nodes: 0,
        };
        Ok(Self {
            http: config_addr("server.http.bind", &config.http.bind)?,
            websocket: optional_config_addr(
                "server.websocket.bind",
                config.websocket.bind.as_deref(),
            )?,
            tcp: ListenerBinds::parse("tcp", &config.tcp.bind, &config.tcp.listeners)?,
            udp: ListenerBinds::parse("udp", &config.udp.bind, &config.udp.listeners)?,
            management: optional_config_addr(
                "server.management.bind",
                config.management.bind.as_deref(),
            )?,
            limits,
            serve: HttpServeConfig {
                allow_without_security: config.http.allow_without_security,
                tls: config.tls.settings()?,
                h2: config.http.h2.settings()?,
                compression: config.http.compression.settings()?,
                static_mounts: Vec::new(),
            },
        })
    }
}

pub(crate) fn process_capabilities(
    server: &ServerSection,
    tasks: &TasksSection,
) -> kxed_core::ProcessCapabilities {
    let mut capabilities = kxed_core::ProcessCapabilities::NONE;
    if server.public.enabled {
        capabilities |= kxed_core::ProcessCapabilities::PUBLIC_CONNECTIONS;
    }
    if tasks.execution_enabled() {
        capabilities |= kxed_core::ProcessCapabilities::TASK_EXECUTION;
    }
    if tasks.scheduling_enabled() {
        capabilities |= kxed_core::ProcessCapabilities::TASK_SCHEDULING;
    }
    capabilities
}

fn bounded_count(key: &str, value: usize, max: usize) -> Result<usize, ConfigError> {
    if (1..=max).contains(&value) {
        Ok(value)
    } else {
        Err(config_error(
            ServerSection::NAMESPACE,
            format!("{key} must be in 1..={max}"),
        ))
    }
}

fn bounded_duration(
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
fn exempt_sources(values: &[String]) -> Result<Vec<ipnet::IpNet>, ConfigError> {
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

fn config_addr(path: &str, value: &str) -> std::result::Result<SocketAddr, ConfigError> {
    value
        .parse::<SocketAddr>()
        .map_err(|error| ConfigError::Value {
            path: path.into(),
            message: error.to_string(),
        })
}

fn optional_config_addr(
    path: &str,
    value: Option<&str>,
) -> std::result::Result<Option<SocketAddr>, ConfigError> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(|value| config_addr(path, value))
        .transpose()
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
