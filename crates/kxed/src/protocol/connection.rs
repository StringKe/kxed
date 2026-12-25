use super::write_timeout::record_write_timeout;
use crate::AppErr;
use crate::connection::{ConnCtx, ConnectionWire, create_connection};
use crate::outbound::ClientFrameReceiver;
use crate::server::{ConnectionAdmission, Runtime};
use kxed_core::RequestContext;
use kxed_core::http::StatusCode;
use kxed_runtime::fabric::Reject;
use kxed_utils::log_gate::LogWindow;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[cfg(test)]
pub(crate) fn new_connection(runtime: &Arc<Runtime>) -> (ConnCtx, ClientFrameReceiver) {
    create_connection(runtime, ConnectionWire::Binary, None)
}

#[cfg(test)]
pub(crate) fn new_ws_connection(runtime: &Arc<Runtime>) -> (ConnCtx, ClientFrameReceiver) {
    create_connection(runtime, ConnectionWire::WebSocket, None)
}

pub(super) fn new_admitted_connection(
    runtime: &Arc<Runtime>,
    wire: ConnectionWire,
    _admission: &ConnectionAdmission,
    request: Option<RequestContext>,
) -> (ConnCtx, ClientFrameReceiver) {
    create_connection(runtime, wire, request)
}

const PROTOCOL_LABELS: [&str; 4] = ["tcp", "websocket", "udp", "other"];

/// handler 返回 503 类（Busy、Closed、PeerDead）是过载或对端状态，随流量逐条放大：只计数，日志经窗口限流。
static PROTOCOL_BUSY: [AtomicU64; 4] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];
static PROTOCOL_BUSY_LOG: LogWindow = LogWindow::new(Duration::from_secs(30));
static PROTOCOL_ERRORS: [AtomicU64; 4] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];
/// UDP 的 handler 错误随 datagram 逐条放大；按协议分窗，一个协议的洪泛不吞掉其他协议的错误日志。
static PROTOCOL_ERROR_LOG: [LogWindow; 4] = [
    LogWindow::new(Duration::from_secs(30)),
    LogWindow::new(Duration::from_secs(30)),
    LogWindow::new(Duration::from_secs(30)),
    LogWindow::new(Duration::from_secs(30)),
];

pub(crate) fn render_protocol_metrics(output: &mut String) {
    for (name, help, counters) in [
        (
            "kxed_protocol_busy_total",
            "Handler results mapped to busy rejections, by protocol.",
            &PROTOCOL_BUSY,
        ),
        (
            "kxed_protocol_error_total",
            "Handler and framer errors that ended a connection or datagram, by protocol.",
            &PROTOCOL_ERRORS,
        ),
    ] {
        let _ = writeln!(output, "# HELP {name} {help}");
        let _ = writeln!(output, "# TYPE {name} counter");
        for (label, counter) in PROTOCOL_LABELS.iter().zip(counters) {
            let _ = writeln!(
                output,
                "{name}{{protocol=\"{label}\"}} {}",
                counter.load(Ordering::Relaxed)
            );
        }
    }
}

fn protocol_index(protocol: &str) -> usize {
    PROTOCOL_LABELS
        .iter()
        .position(|label| *label == protocol)
        .unwrap_or(PROTOCOL_LABELS.len() - 1)
}

fn protocol_busy_counter(protocol: &str) -> &'static AtomicU64 {
    &PROTOCOL_BUSY[protocol_index(protocol)]
}

fn protocol_error_counter(protocol: &str) -> &'static AtomicU64 {
    &PROTOCOL_ERRORS[protocol_index(protocol)]
}

/// 与 HTTP 响应的状态码语义一致：4xx 是对端或协议问题，只记 debug；503 类只计数并限流；其余 5xx 才是 handler 内部错误，逐条计数并按协议限流记 error。
/// 错误文本可能含业务数据不输出，`request_id` 把这条日志关联到具体连接。
pub(super) fn log_protocol_error(
    protocol: &'static str,
    handler: &'static str,
    lifecycle: &'static str,
    request_id: Option<&str>,
    error: &AppErr,
) {
    log_protocol_error_in(
        &PROTOCOL_BUSY_LOG,
        &PROTOCOL_ERROR_LOG[protocol_index(protocol)],
        protocol,
        handler,
        lifecycle,
        request_id,
        error,
    );
}

fn log_protocol_error_in(
    busy_window: &LogWindow,
    error_window: &LogWindow,
    protocol: &'static str,
    handler: &'static str,
    lifecycle: &'static str,
    request_id: Option<&str>,
    error: &AppErr,
) {
    let status = error.status().as_u16();
    if error.status() == StatusCode::SERVICE_UNAVAILABLE {
        protocol_busy_counter(protocol).fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = busy_window.admit(Instant::now()) {
            tracing::warn!(
                category = "overload",
                status,
                handler,
                protocol,
                lifecycle,
                request_id,
                suppressed,
                "protocol handler rejected as busy"
            );
        }
    } else if error.status().is_server_error() {
        protocol_error_counter(protocol).fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = error_window.admit(Instant::now()) {
            tracing::error!(
                category = "app_error",
                status,
                handler,
                protocol,
                lifecycle,
                request_id,
                suppressed,
                "protocol handler failed"
            );
        }
    } else {
        tracing::debug!(
            category = "client_error",
            status,
            handler,
            protocol,
            lifecycle,
            request_id,
            "protocol input rejected"
        );
    }
}

/// writer 丢弃一帧未通过出站校验的数据：4xx 是这一帧自身越界，连接照常，记 WARN；5xx 才是框架内部失败。
pub(super) fn log_writer_reject(protocol: &'static str, reject: Reject) {
    let status = AppErr::from(reject).status();
    if status.is_server_error() {
        tracing::error!(
            category = "validation",
            status = status.as_u16(),
            handler = "writer",
            protocol,
            lifecycle = "encode",
            "protocol writer rejected a frame"
        );
    } else {
        tracing::warn!(
            category = "validation",
            status = status.as_u16(),
            handler = "writer",
            protocol,
            lifecycle = "encode",
            "protocol writer dropped a frame"
        );
    }
}

pub(super) fn log_connection_drain_timeout(protocol: &'static str) {
    record_write_timeout(protocol, "drain");
    tracing::warn!(
        category = "timeout",
        status = "aborted",
        handler = "writer",
        protocol,
        lifecycle = "drain",
        "protocol writer drain deadline elapsed"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::support::EventCount;

    fn busy() -> AppErr {
        AppErr::from(Reject::Busy)
    }

    fn hour_window() -> LogWindow {
        LogWindow::new(Duration::from_secs(3600))
    }

    fn log_datagram_error(busy_window: &LogWindow, error_window: &LogWindow, error: &AppErr) {
        log_protocol_error_in(
            busy_window,
            error_window,
            "test-only",
            "datagram",
            "finished",
            None,
            error,
        );
    }

    #[test]
    fn busy_rejects_are_counted_and_never_logged_as_errors() {
        let counter = protocol_busy_counter("test-only");
        let before = counter.load(Ordering::Relaxed);
        let (window, error_window) = (hour_window(), hour_window());
        let (errors, error_count) = EventCount::at(tracing::Level::ERROR);
        tracing::subscriber::with_default(errors, || {
            kxed_core::testing::pin_callsite_interest();
            for _ in 0..50 {
                log_datagram_error(&window, &error_window, &busy());
            }
        });
        assert_eq!(error_count.load(Ordering::SeqCst), 0);
        assert_eq!(counter.load(Ordering::Relaxed) - before, 50);

        let (window, error_window) = (hour_window(), hour_window());
        let (warnings, warn_count) = EventCount::at(tracing::Level::WARN);
        tracing::subscriber::with_default(warnings, || {
            kxed_core::testing::pin_callsite_interest();
            for _ in 0..50 {
                log_datagram_error(&window, &error_window, &busy());
            }
        });
        assert_eq!(warn_count.load(Ordering::SeqCst), 1);
        let mut rendered = String::new();
        render_protocol_metrics(&mut rendered);
        assert!(rendered.contains("kxed_protocol_busy_total{protocol=\"other\"}"));
    }

    #[test]
    fn internal_errors_are_counted_and_logged_at_error_once_per_window() {
        let counter = protocol_error_counter("test-only");
        let before = counter.load(Ordering::Relaxed);
        let (window, error_window) = (hour_window(), hour_window());
        let (errors, error_count) = EventCount::at(tracing::Level::ERROR);
        tracing::subscriber::with_default(errors, || {
            kxed_core::testing::pin_callsite_interest();
            for _ in 0..50 {
                log_datagram_error(
                    &window,
                    &error_window,
                    &AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "x"),
                );
            }
        });
        assert_eq!(error_count.load(Ordering::SeqCst), 1);
        assert_eq!(counter.load(Ordering::Relaxed) - before, 50);
        let mut rendered = String::new();
        render_protocol_metrics(&mut rendered);
        assert!(rendered.contains("kxed_protocol_error_total{protocol=\"other\"}"));
    }
}
