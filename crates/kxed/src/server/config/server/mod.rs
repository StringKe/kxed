mod compression;
mod grpc;
mod h2;
mod http;
mod listeners;
mod shutdown;
mod tls;
mod values;

#[cfg(feature = "compression")]
pub(crate) use compression::CompressionLevel;
pub(crate) use compression::CompressionSettings;
pub(crate) use grpc::{GrpcLimits, is_grpc};
pub(crate) use h2::H2Settings;
pub(crate) use listeners::{ListenerBinds, validate_name as validate_listener_name};
pub(crate) use shutdown::ShutdownBudget;
pub(crate) use tls::{TlsKeyExchangePolicy, TlsSettings};
pub(crate) use values::validate_udp_idle_timeout;
use values::{
    bounded_count, bounded_duration, config_addr, exempt_sources, optional_config_addr,
    slow_threshold,
};

use super::limits::{
    DEFAULT_CONNECTIONS, DEFAULT_CONNECTIONS_PER_SOURCE, DEFAULT_DISPATCH_TIMEOUT,
    DEFAULT_UDP_BINDINGS, DEFAULT_WEBSOCKET_READ_IDLE, MAX_CONNECTION_LIMIT, MAX_HTTP_BODY_LIMIT,
    MAX_HTTP_IN_FLIGHT_LIMIT, MAX_UDP_BINDING_LIMIT, TransportLimits,
};
use super::tasks::TasksConfig;
use super::{ConfigError, ConfigSection, EnabledSection, config_error};
use http::HttpListenerSection;
use listeners::NamedBindSection;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub(crate) struct HttpListenerConfig {
    pub(crate) bind: Option<SocketAddr>,
    pub(crate) max_body_bytes: Option<usize>,
}

#[derive(Clone)]
pub(crate) struct ServerBindings {
    pub(crate) role: kxed_core::ProcessRole,
    pub(crate) multi_process: bool,
    pub(crate) http: SocketAddr,
    pub(crate) http_listeners: BTreeMap<String, HttpListenerConfig>,
    pub(crate) websocket: Option<SocketAddr>,
    pub(crate) tcp: ListenerBinds,
    pub(crate) udp: ListenerBinds,
    pub(crate) management: Option<SocketAddr>,
    /// `server.addr_file`：就绪后把实际监听地址原子写成 JSON。
    pub(crate) addr_file: Option<PathBuf>,
    pub(crate) limits: TransportLimits,
    pub(crate) serve: HttpServeConfig,
}

impl ServerBindings {
    /// 显式开启 `server.multi_process` 或以拆分角色（`web`/`worker`）运行时，进程明确处于多进程拓扑。
    pub(crate) fn is_multi_process(&self) -> bool {
        self.multi_process || self.role != kxed_core::ProcessRole::All
    }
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
    pub(crate) static_spas: Vec<super::static_files::StaticSpa>,
}

#[derive(serde::Deserialize)]
pub(crate) struct ServerConfig {
    #[serde(default)]
    role: kxed_core::ProcessRole,
    #[serde(default)]
    multi_process: bool,
    #[serde(rename = "public")]
    public: EnabledSection,
    http: HttpListenerSection,
    #[serde(default)]
    websocket: WebSocketListenerSection,
    tcp: TcpListenerSection,
    udp: UdpListenerSection,
    connections: ConnectionsSection,
    shutdown: shutdown::ShutdownSection,
    #[serde(default)]
    management: OptionalListenerSection,
    tls: tls::TlsSection,
    #[serde(default)]
    addr_file: Option<String>,
    #[serde(with = "kxed_duration")]
    slow_poll_threshold: Duration,
}

#[derive(serde::Deserialize)]
struct TcpListenerSection {
    bind: String,
    #[serde(default)]
    listeners: BTreeMap<String, NamedBindSection>,
    #[serde(with = "kxed_duration")]
    first_frame_timeout: Duration,
    #[serde(with = "kxed_duration")]
    read_idle_timeout: Duration,
}

#[derive(serde::Deserialize)]
struct UdpListenerSection {
    bind: String,
    #[serde(default)]
    listeners: BTreeMap<String, NamedBindSection>,
    #[serde(with = "kxed_duration")]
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
    #[serde(default, with = "kxed_duration")]
    read_idle_timeout: Option<Duration>,
}

#[derive(Default, serde::Deserialize)]
struct OptionalListenerSection {
    bind: Option<String>,
}

kxed_core::config_section!(ServerConfig, secret_keys = ["tls.acme.dns.api_token"]);

impl ConfigSection for ServerConfig {
    const NAMESPACE: &'static str = "server";

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "role": "all",
            "multi_process": false,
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
            "shutdown": shutdown::defaults(),
            "management": { "bind": null },
            "tls": tls::defaults(),
            "addr_file": null,
            "slow_poll_threshold": "100ms"
        })
    }

    fn validate(&self) -> std::result::Result<(), ConfigError> {
        ServerBindings::try_from(self).map(|_| ())
    }
}

impl TryFrom<&ServerConfig> for ServerBindings {
    type Error = ConfigError;

    fn try_from(config: &ServerConfig) -> std::result::Result<Self, Self::Error> {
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
        let http_max_body_bytes = bounded_count(
            "http.max_body_bytes",
            config.http.max_body_bytes,
            MAX_HTTP_BODY_LIMIT,
        )?;
        let http_listeners = config
            .http
            .listeners
            .iter()
            .map(|(name, section)| {
                let bind_path = format!("server.http.listeners.{name}.bind");
                validate_listener_name(&bind_path, name)?;
                let bind = optional_config_addr(&bind_path, section.bind.as_deref())?;
                let max_body_bytes = match section.max_body_bytes {
                    Some(limit) => Some(bounded_count(
                        &format!("http.listeners.{name}.max_body_bytes"),
                        limit,
                        MAX_HTTP_BODY_LIMIT,
                    )?),
                    None => None,
                };
                Ok((
                    name.clone(),
                    HttpListenerConfig {
                        bind,
                        max_body_bytes,
                    },
                ))
            })
            .collect::<Result<BTreeMap<_, _>, ConfigError>>()?;
        let listener_max_body_bytes = http_listeners
            .values()
            .filter_map(|cfg| cfg.max_body_bytes)
            .max()
            .unwrap_or(0);
        let grpc = config
            .http
            .grpc
            .limits(config.http.h2.settings()?.is_some())?;
        let limits = TransportLimits {
            http_max_in_flight,
            http_timeouts: config.http.timeouts()?,
            http_max_body_bytes,
            http_max_in_flight_body_bytes: config.http.in_flight_body_bytes(
                http_max_body_bytes,
                listener_max_body_bytes,
                grpc.max_message_bytes,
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
            grpc,
            slow_poll_threshold: slow_threshold("slow_poll_threshold", config.slow_poll_threshold)?,
            http_slow_request_threshold: slow_threshold(
                "http.slow_request_threshold",
                config.http.slow_request_threshold,
            )?,
            http_access_log: config.http.access_log.enabled,
            shutdown: config.shutdown.budget()?,
        };
        Ok(Self {
            role: config.role,
            multi_process: config.multi_process,
            http: config_addr("server.http.bind", &config.http.bind)?,
            http_listeners,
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
            addr_file: config
                .addr_file
                .as_deref()
                .filter(|path| !path.trim().is_empty())
                .map(PathBuf::from),
            limits,
            serve: HttpServeConfig {
                allow_without_security: config.http.allow_without_security,
                tls: config.tls.settings()?,
                h2: config.http.h2.settings()?,
                compression: config.http.compression.settings()?,
                static_mounts: Vec::new(),
                static_spas: Vec::new(),
            },
        })
    }
}

pub(crate) fn process_capabilities(
    server: &ServerConfig,
    tasks: &TasksConfig,
) -> kxed_core::ProcessCapabilities {
    use kxed_core::{ProcessCapabilities, ProcessRole};
    let mut capabilities = ProcessCapabilities::NONE;
    if server.public.enabled && server.role != ProcessRole::Worker {
        capabilities |= ProcessCapabilities::PUBLIC_CONNECTIONS;
    }
    if server.role != ProcessRole::Web {
        if tasks.execution_enabled() {
            capabilities |= ProcessCapabilities::TASK_EXECUTION;
        }
        if tasks.scheduling_enabled() {
            capabilities |= ProcessCapabilities::TASK_SCHEDULING;
        }
    }
    capabilities
}
