use super::http_connections::HttpTimeouts;
use crate::{ConfigError, ConfigSection};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::sync::watch;

mod residents;
mod tasks;

pub(crate) use residents::ResidentsSection;
pub(crate) use tasks::{
    validate_task_concurrency, validate_task_settings, TaskStorageBackend, TasksSection,
};
pub use tasks::{
    MAX_TASK_ADMISSION_TIMEOUT_LIMIT, MAX_TASK_CONCURRENCY_LIMIT,
    MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT, MAX_TASK_SCHEDULED_CAPACITY_LIMIT,
    MAX_TASK_SCHEDULED_HORIZON_LIMIT, MIN_TASK_CRON_RESUME_FENCE,
};

/// 业务 HTTP request 并发配置的公开上限。
pub const MAX_HTTP_IN_FLIGHT_LIMIT: usize = 65_536;
/// UDP Presence 空闲 binding 的公开最长保留时间。
pub const MAX_UDP_IDLE_TIMEOUT_LIMIT: Duration = Duration::from_secs(60 * 60);
pub(crate) const DEFAULT_HTTP_MAX_IN_FLIGHT: usize = 4_096;
pub(crate) const MAX_HTTP_TIMEOUT_LIMIT: Duration = Duration::from_secs(60 * 60);

pub(crate) async fn wait_for_watch(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopped| *stopped).await;
}

/// 注册后 SIGTERM/SIGINT 不再走默认的立即终止，启动期与停机期的信号都只能由持有者处理。
pub(crate) struct ShutdownSignals {
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
}

impl ShutdownSignals {
    pub(crate) fn register() -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            Ok(Self {
                terminate: signal(SignalKind::terminate())?,
                interrupt: signal(SignalKind::interrupt())?,
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {})
        }
    }

    pub(crate) async fn recv(&mut self) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = self.terminate.recv() => Ok(()),
                _ = self.interrupt.recv() => Ok(()),
            }
        }
        #[cfg(not(unix))]
        {
            tokio::signal::ctrl_c().await
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ServerBindings {
    pub(crate) http: SocketAddr,
    pub(crate) http_max_in_flight: usize,
    pub(crate) http_timeouts: HttpTimeouts,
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
    #[serde(with = "humantime_serde")]
    body_idle_timeout: Duration,
    #[serde(with = "humantime_serde")]
    body_timeout: Duration,
    #[serde(with = "humantime_serde")]
    write_idle_timeout: Duration,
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
                "max_in_flight": DEFAULT_HTTP_MAX_IN_FLIGHT,
                "body_idle_timeout": "30s",
                "body_timeout": "5m",
                "write_idle_timeout": "60s"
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
            http_timeouts: validate_http_timeouts(&config.http)?,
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

fn validate_http_timeouts(http: &HttpListenerSection) -> Result<HttpTimeouts, ConfigError> {
    for (name, timeout) in [
        ("body_idle_timeout", http.body_idle_timeout),
        ("body_timeout", http.body_timeout),
        ("write_idle_timeout", http.write_idle_timeout),
    ] {
        if timeout.is_zero() || timeout > MAX_HTTP_TIMEOUT_LIMIT {
            return Err(config_error(
                ServerSection::NAMESPACE,
                format!("http.{name} must be positive and at most {MAX_HTTP_TIMEOUT_LIMIT:?}"),
            ));
        }
    }
    if http.body_idle_timeout > http.body_timeout {
        return Err(config_error(
            ServerSection::NAMESPACE,
            "http.body_idle_timeout must not exceed http.body_timeout",
        ));
    }
    Ok(HttpTimeouts {
        body_idle: http.body_idle_timeout,
        body_total: http.body_timeout,
        write_idle: http.write_idle_timeout,
    })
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
