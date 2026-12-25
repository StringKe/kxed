use kxed_core::{ConfigError, ConfigSection};
use tokio::sync::watch;

mod dispatch;
mod limits;
mod residents;
mod server;
mod static_files;
mod tasks;

pub(crate) use dispatch::DispatchConfig;
pub(crate) use limits::{HTTP_BODY_BUDGET_UNIT, MAX_HTTP_TIMEOUT_LIMIT, TransportLimits};
pub use limits::{
    MAX_CONNECTION_LIMIT, MAX_HTTP_BODY_LIMIT, MAX_HTTP_IN_FLIGHT_LIMIT, MAX_UDP_BINDING_LIMIT,
    MAX_UDP_IDLE_TIMEOUT_LIMIT,
};
pub(crate) use residents::ResidentsConfig;
#[cfg(feature = "compression")]
pub(crate) use server::CompressionLevel;
pub(crate) use server::{
    CompressionSettings, H2Settings, HttpListenerConfig, HttpServeConfig, ListenerBinds,
    ServerBindings, ServerConfig, TlsKeyExchangePolicy, TlsSettings, is_grpc, process_capabilities,
    validate_listener_name, validate_udp_idle_timeout,
};
#[cfg(feature = "static-files")]
pub(crate) use static_files::IMMUTABLE_MATCH;
pub(crate) use static_files::{StaticFilesConfig, StaticMount, StaticSpa};
pub use tasks::{
    MAX_TASK_ADMISSION_TIMEOUT_LIMIT, MAX_TASK_CONCURRENCY_LIMIT,
    MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT, MAX_TASK_SCHEDULED_CAPACITY_LIMIT,
    MAX_TASK_SCHEDULED_HORIZON_LIMIT, MIN_TASK_CRON_RESUME_FENCE,
};
pub(crate) use tasks::{
    TaskStorageBackend, TasksConfig, validate_task_concurrency, validate_task_settings,
};

pub(crate) async fn wait_for_watch(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopped| *stopped).await;
}

/// 接管 SIGTERM/SIGINT 信号流（屏蔽操作系统默认的立即终止），由持有者统一驱动启动期与停机期收尾。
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
            use tokio::signal::unix::{SignalKind, signal};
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

    pub(crate) async fn recv(&mut self) -> std::io::Result<ShutdownSignal> {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = self.terminate.recv() => Ok(ShutdownSignal::Terminate),
                _ = self.interrupt.recv() => Ok(ShutdownSignal::Interrupt),
            }
        }
        // Windows 的关机与服务停止通知对应进程管理器的 SIGTERM，Ctrl-C 对应交互式中断。
        #[cfg(windows)]
        {
            let mut shutdown = tokio::signal::windows::ctrl_shutdown()?;
            tokio::select! {
                _ = shutdown.recv() => Ok(ShutdownSignal::Terminate),
                interrupted = tokio::signal::ctrl_c() => interrupted.map(|()| ShutdownSignal::Interrupt),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            tokio::signal::ctrl_c()
                .await
                .map(|()| ShutdownSignal::Interrupt)
        }
    }
}

/// 进程管理器的 SIGTERM 才等负载均衡摘除；交互式 Ctrl-C 直接收尾。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShutdownSignal {
    Terminate,
    Interrupt,
}

#[derive(serde::Deserialize)]
pub(super) struct EnabledSection {
    #[serde(rename = "enabled")]
    pub(super) enabled: bool,
}

fn config_error(namespace: &'static str, message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace,
        message: message.into(),
    }
}
