use super::write_timeout::record_write_timeout;
use crate::log_window::LogWindow;
use crate::{
    create_connection, AppErr, ClientFrameReceiver, ConnCtx, ConnectionAdmission, ConnectionWire,
    Reject, RequestContext, Runtime,
};
use axum::http::StatusCode;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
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

pub(crate) fn render_protocol_busy_metrics(output: &mut String) {
    let _ = writeln!(output, "# TYPE kxed_protocol_busy_total counter");
    for (label, counter) in PROTOCOL_LABELS.iter().zip(&PROTOCOL_BUSY) {
        let _ = writeln!(
            output,
            "kxed_protocol_busy_total{{protocol=\"{label}\"}} {}",
            counter.load(Ordering::Relaxed)
        );
    }
}

fn protocol_busy_counter(protocol: &str) -> &'static AtomicU64 {
    let index = PROTOCOL_LABELS
        .iter()
        .position(|label| *label == protocol)
        .unwrap_or(PROTOCOL_LABELS.len() - 1);
    &PROTOCOL_BUSY[index]
}

/// 与 HTTP 响应的状态码语义一致：4xx 是对端或协议问题，只记 debug；503 类只计数并限流；其余 5xx 才是 handler 内部错误，记 error。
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
        protocol,
        handler,
        lifecycle,
        request_id,
        error,
    );
}

fn log_protocol_error_in(
    window: &LogWindow,
    protocol: &'static str,
    handler: &'static str,
    lifecycle: &'static str,
    request_id: Option<&str>,
    error: &AppErr,
) {
    let status = error.status().as_u16();
    if error.status() == StatusCode::SERVICE_UNAVAILABLE {
        protocol_busy_counter(protocol).fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = window.admit(Instant::now()) {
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
        tracing::error!(
            category = "app_error",
            status,
            handler,
            protocol,
            lifecycle,
            request_id,
            "protocol handler failed"
        );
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
    use crate::protocol::test_support::EventCount;

    fn busy() -> AppErr {
        AppErr::from(Reject::Busy)
    }

    #[test]
    fn busy_rejects_are_counted_and_never_logged_as_errors() {
        let counter = protocol_busy_counter("test-only");
        let before = counter.load(Ordering::Relaxed);
        let window = LogWindow::new(Duration::from_secs(3600));
        let (errors, error_count) = EventCount::at(tracing::Level::ERROR);
        tracing::subscriber::with_default(errors, || {
            kxed_core::testing::pin_callsite_interest();
            for _ in 0..50 {
                log_protocol_error_in(&window, "test-only", "datagram", "finished", None, &busy());
            }
        });
        assert_eq!(error_count.load(Ordering::SeqCst), 0);
        assert_eq!(counter.load(Ordering::Relaxed) - before, 50);

        let window = LogWindow::new(Duration::from_secs(3600));
        let (warnings, warn_count) = EventCount::at(tracing::Level::WARN);
        tracing::subscriber::with_default(warnings, || {
            kxed_core::testing::pin_callsite_interest();
            for _ in 0..50 {
                log_protocol_error_in(&window, "test-only", "datagram", "finished", None, &busy());
            }
        });
        assert_eq!(warn_count.load(Ordering::SeqCst), 1);
        let mut rendered = String::new();
        render_protocol_busy_metrics(&mut rendered);
        assert!(rendered.contains("kxed_protocol_busy_total{protocol=\"other\"}"));
    }

    #[test]
    fn internal_errors_still_log_at_error() {
        let window = LogWindow::new(Duration::from_secs(3600));
        let (errors, error_count) = EventCount::at(tracing::Level::ERROR);
        tracing::subscriber::with_default(errors, || {
            kxed_core::testing::pin_callsite_interest();
            log_protocol_error_in(
                &window,
                "udp",
                "datagram",
                "finished",
                None,
                &AppErr::message("x"),
            );
        });
        assert_eq!(error_count.load(Ordering::SeqCst), 1);
    }
}
