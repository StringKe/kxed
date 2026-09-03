use crate::{ConfigError, ConfigSection};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::sync::watch;

#[cfg(feature = "livewire")]
pub(crate) mod livewire;
mod residents;
mod tasks;

#[cfg(feature = "livewire")]
pub(crate) use livewire::LivewireSection;
pub(crate) use residents::ResidentsSection;
pub(crate) use tasks::{validate_task_concurrency, TasksSection};
pub use tasks::{
    MAX_TASK_ADMISSION_TIMEOUT_LIMIT, MAX_TASK_CONCURRENCY_LIMIT,
    MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT, MAX_TASK_SCHEDULED_CAPACITY_LIMIT,
    MAX_TASK_SCHEDULED_HORIZON_LIMIT,
};

/// 业务 HTTP request 并发配置的公开上限。
pub const MAX_HTTP_IN_FLIGHT_LIMIT: usize = 65_536;
/// UDP Presence 空闲 binding 的公开最长保留时间。
pub const MAX_UDP_IDLE_TIMEOUT_LIMIT: Duration = Duration::from_secs(60 * 60);
pub(crate) const DEFAULT_HTTP_MAX_IN_FLIGHT: usize = 4_096;

pub(crate) async fn wait_for_watch(shutdown: &mut watch::Receiver<bool>) {
    if *shutdown.borrow() {
        return;
    }
    while shutdown.changed().await.is_ok() {
        if *shutdown.borrow() {
            return;
        }
    }
}

pub(crate) async fn wait_for_shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = sigterm.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ServerBindings {
    pub(crate) http: SocketAddr,
    pub(crate) http_max_in_flight: usize,
    pub(crate) websocket: Option<SocketAddr>,
    pub(crate) tcp: SocketAddr,
    pub(crate) udp: SocketAddr,
    pub(crate) udp_idle_timeout: Duration,
    pub(crate) management: Option<SocketAddr>,
}

#[derive(serde::Deserialize)]
pub(super) struct ServerSection {
    #[serde(rename = "public")]
    public: EnabledSection,
    http: HttpListenerSection,
    #[serde(default)]
    websocket: OptionalListenerSection,
    tcp: ListenerSection,
    udp: UdpListenerSection,
    #[serde(default)]
    management: OptionalListenerSection,
}

#[derive(serde::Deserialize)]
struct ListenerSection {
    bind: String,
}

#[derive(serde::Deserialize)]
struct HttpListenerSection {
    bind: String,
    max_in_flight: usize,
}

#[derive(serde::Deserialize)]
struct UdpListenerSection {
    bind: String,
    #[serde(with = "humantime_serde")]
    idle_timeout: Duration,
}

#[derive(Default, serde::Deserialize)]
struct OptionalListenerSection {
    bind: Option<String>,
}

#[derive(serde::Deserialize)]
pub(super) struct EnabledSection {
    #[serde(rename = "enabled")]
    pub(super) enabled: bool,
}

impl ConfigSection for ServerSection {
    const NAMESPACE: &'static str = "server";

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "public": { "enabled": true },
            "http": {
                "bind": "127.0.0.1:8080",
                "max_in_flight": DEFAULT_HTTP_MAX_IN_FLIGHT
            },
            "websocket": { "bind": null },
            "tcp": { "bind": "127.0.0.1:9443" },
            "udp": {
                "bind": "127.0.0.1:9444",
                "idle_timeout": "30s"
            },
            "management": { "bind": null }
        })
    }

    fn validate(&self) -> std::result::Result<(), ConfigError> {
        ServerBindings::try_from(self).map(|_| ())
    }
}

impl TryFrom<&ServerSection> for ServerBindings {
    type Error = ConfigError;

    fn try_from(config: &ServerSection) -> std::result::Result<Self, Self::Error> {
        if config.http.max_in_flight == 0 || config.http.max_in_flight > MAX_HTTP_IN_FLIGHT_LIMIT {
            return Err(config_error(
                ServerSection::NAMESPACE,
                format!("http.max_in_flight must be in 1..={MAX_HTTP_IN_FLIGHT_LIMIT}"),
            ));
        }
        validate_udp_idle_timeout(config.udp.idle_timeout)?;
        Ok(Self {
            http: config_addr("server.http.bind", &config.http.bind)?,
            http_max_in_flight: config.http.max_in_flight,
            websocket: optional_config_addr(
                "server.websocket.bind",
                config.websocket.bind.as_deref(),
            )?,
            tcp: config_addr("server.tcp.bind", &config.tcp.bind)?,
            udp: config_addr("server.udp.bind", &config.udp.bind)?,
            udp_idle_timeout: config.udp.idle_timeout,
            management: optional_config_addr(
                "server.management.bind",
                config.management.bind.as_deref(),
            )?,
        })
    }
}

pub(super) fn process_capabilities(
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

fn config_error(namespace: &'static str, message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace,
        message: message.into(),
    }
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
