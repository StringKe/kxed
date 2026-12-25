//! Livecell HTTP 出口的响应构造：状态码、`Retry-After`、重挂信号与错误 JSON 统一在此成形，转发路径与本地路径共用同一套格式。

use super::super::forward::{
    ForwardFailure, LcOp, LivecellForward, RETRY_AFTER, unavailable_response_body,
};
use super::super::session_cookie;
use kxed_core::http::StatusCode;
use kxed_core::http::body::Body;
use kxed_core::http::header::CONTENT_TYPE;
use kxed_core::http::response::IntoResponse;
use kxed_livecell::{LivecellRuntime, ProtocolError};
use std::sync::Arc;

pub(crate) fn status_with_cookie(
    http_status: u16,
    body: bytes::Bytes,
    session: Option<&str>,
) -> kxed_core::http::response::Response {
    let status = StatusCode::from_u16(http_status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut response = json_bytes(status, body);
    if let Some(session) = session {
        session_cookie::apply(&mut response, session);
    }
    response
}

pub(crate) fn remount_reply(
    status: StatusCode,
    body: bytes::Bytes,
) -> kxed_core::http::response::Response {
    json_bytes(status, body)
}

/// owner 停止接纳：recovery 开启时让浏览器迁往存活节点重挂，关闭时回可重试的 503。
pub(super) fn draining_reply(
    forward: &LivecellForward,
    probe: &super::command::MessageProbe,
) -> kxed_core::http::response::Response {
    if !forward.is_recovery_enabled() {
        return retry_after(StatusCode::SERVICE_UNAVAILABLE);
    }
    let body = unavailable_response_body(&probe.page, probe.revision, Some(&probe.event_id));
    remount_reply(StatusCode::OK, body)
}

pub(crate) fn failure_response(
    forward: &Arc<LivecellForward>,
    op: LcOp,
    failure: &ForwardFailure,
) -> kxed_core::http::response::Response {
    forward.record_failure(op, failure);
    if matches!(failure, ForwardFailure::Unsettled(_)) {
        return crate::livecell::error_response::runtime_error_response(failure.runtime_error());
    }
    let status =
        StatusCode::from_u16(failure.http_status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    retry_after(status)
}

pub(crate) fn retry_after(status: StatusCode) -> kxed_core::http::response::Response {
    let mut response = json_bytes(
        status,
        serde_json::to_vec(&serde_json::json!({
            "error": "Livecell forward is temporarily unavailable"
        }))
        .expect("Livecell forward error JSON"),
    );
    response.headers_mut().insert(
        kxed_core::http::header::RETRY_AFTER,
        RETRY_AFTER.parse().expect("retry after"),
    );
    response
}

// 探针失败或 kind 不符时交给 engine 执行完整协议校验并返回标准 400 错误响应。
pub(crate) fn decode_error_response(
    runtime: &LivecellRuntime,
    body: &[u8],
) -> kxed_core::http::response::Response {
    match runtime.decode_message(body) {
        Ok(_) => protocol_error_response(ProtocolError::InvalidOperations),
        Err(error) => protocol_error_response(error),
    }
}

pub(crate) fn protocol_error_response(error: ProtocolError) -> kxed_core::http::response::Response {
    let status = match error {
        ProtocolError::MessageTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::BAD_REQUEST,
    };
    json_bytes(
        status,
        crate::livecell::error_response::error_body(
            status,
            error.to_string(),
            Some("livecell_protocol_invalid"),
            None,
        ),
    )
}

pub(crate) fn json_bytes(
    status: StatusCode,
    bytes: impl Into<Body>,
) -> kxed_core::http::response::Response {
    (
        status,
        [(CONTENT_TYPE, "application/json; charset=utf-8")],
        Into::<Body>::into(bytes),
    )
        .into_response()
}
