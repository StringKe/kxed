use crate::{
    create_connection, AppErr, ClientFrameReceiver, ConnCtx, ConnectionAdmission, ConnectionWire,
    RequestContext, Runtime,
};
use std::sync::Arc;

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

/// 与 HTTP 响应的状态码语义一致：4xx 是对端或协议问题，只记 debug；5xx 才是 handler 内部错误，记 error。
pub(super) fn log_protocol_error(
    protocol: &'static str,
    handler: &'static str,
    lifecycle: &'static str,
    error: &AppErr,
) {
    let status = error.status().as_u16();
    if error.status().is_server_error() {
        tracing::error!(
            category = "app_error",
            status,
            handler,
            protocol,
            lifecycle,
            "protocol handler failed"
        );
    } else {
        tracing::debug!(
            category = "client_error",
            status,
            handler,
            protocol,
            lifecycle,
            "protocol input rejected"
        );
    }
}

pub(super) fn log_connection_drain_timeout(protocol: &'static str) {
    tracing::warn!(
        category = "timeout",
        status = "aborted",
        handler = "writer",
        protocol,
        lifecycle = "drain",
        "protocol writer drain deadline elapsed"
    );
}
