//! 单一指标采集入口与可插拔导出槽：核心热路径只写入一次，
//! Prometheus `/metrics` 与可选的 OTel `MetricSink` 共享同一采集面，消除双写。

use super::http_latency::HttpLatency;
use arc_swap::ArcSwapOption;
use kxed_core::http::{Method, StatusCode};
use std::sync::Arc;
use std::time::Duration;

/// 可插拔指标下沉接口（例如 OTel Meter Exporter）。
pub(crate) trait MetricSink: Send + Sync + 'static {
    fn on_http_request_started(&self, method: &Method);
    fn on_http_request_finished(&self, method: &Method);
    fn on_http_request_duration(
        &self,
        method: &Method,
        route: &str,
        status: StatusCode,
        elapsed: Duration,
    );
}

static ACTIVE_SINK: ArcSwapOption<Arc<dyn MetricSink>> = ArcSwapOption::const_empty();

/// 安装可插拔指标下游（如 OTel Meter）；未安装时热路径仅做一次空指针读取。
#[cfg(feature = "otel")]
pub(crate) fn install_sink(sink: Arc<dyn MetricSink>) {
    ACTIVE_SINK.store(Some(Arc::new(sink)));
}

/// 卸载当前可插拔指标下游。
#[cfg(feature = "otel")]
pub(crate) fn uninstall_sink() {
    ACTIVE_SINK.store(None);
}

/// 统一 HTTP 请求进入埋点；返回是否向可插拔下游计入了在途数，析构时据此对称减回。
pub(crate) fn record_http_started(method: &Method) -> bool {
    let guard = ACTIVE_SINK.load();
    let Some(sink) = guard.as_ref() else {
        return false;
    };
    sink.on_http_request_started(method);
    true
}

/// 统一 HTTP 请求结束埋点。
pub(crate) fn record_http_finished(method: &Method) {
    if let Some(sink) = ACTIVE_SINK.load().as_ref() {
        sink.on_http_request_finished(method);
    }
}

/// 统一 HTTP 延迟采集入口：单次记录同时更新核心 `HttpLatency` 直方图并广播到已插拔的 `MetricSink`。
pub(crate) fn record_http_duration(
    latency: &HttpLatency,
    method: &Method,
    route: &str,
    status: StatusCode,
    elapsed: Duration,
) {
    latency.record(method, route, status, elapsed);
    if let Some(sink) = ACTIVE_SINK.load().as_ref() {
        sink.on_http_request_duration(method, route, status, elapsed);
    }
}
