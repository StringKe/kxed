//! OpenTelemetry 导出：`telemetry` 配置段始终认领，导出实现只在 `otel` feature 下编译。

#[cfg(feature = "otel")]
mod bridge;
mod config;
#[cfg(feature = "otel")]
mod export;
#[cfg(feature = "otel")]
pub(crate) mod http_metrics;
#[cfg(feature = "otel")]
mod span;
#[cfg(feature = "otel")]
mod subscriber;

#[cfg(feature = "otel")]
pub(crate) use bridge::publish as publish_metrics;
#[cfg(all(test, feature = "otel"))]
pub(crate) use config::OtlpProtocol;
pub(crate) use config::TelemetryConfig;
#[cfg(feature = "otel")]
pub(crate) use config::TelemetrySettings;
#[cfg(feature = "otel")]
use export::build;
#[cfg(feature = "otel")]
pub(crate) use export::Providers;
#[cfg(feature = "otel")]
use span::install_hooks;
#[cfg(feature = "otel")]
pub(crate) use span::link;
#[cfg(feature = "otel")]
pub(crate) use subscriber::install;

#[cfg(feature = "otel")]
static TRACES_INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "otel")]
pub(crate) fn traces_installed() -> bool {
    TRACES_INSTALLED.load(std::sync::atomic::Ordering::Relaxed)
}

/// OTel layer 进入全局 subscriber 后才置位，请求 span 据此决定是否关联远端父节点。
#[cfg(feature = "otel")]
pub(crate) fn mark_traces_installed() {
    TRACES_INSTALLED.store(true, std::sync::atomic::Ordering::Relaxed);
}
