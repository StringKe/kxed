//! owner 侧通知动作失败的跨节点回执：失败种类随回复回到接入节点，还原成同一个 RuntimeError。

use crate::livecell::forward::{InboundFailure, LcReply};
use bytes::Bytes;
use kxed_livecell::{FieldErrors, LiveError, LiveErrorKind, RuntimeError};

pub(super) fn owner_failure(error: RuntimeError) -> Result<(LcReply, Bytes), InboundFailure> {
    if matches!(
        error,
        RuntimeError::SessionNotFound | RuntimeError::NotificationNotFound
    ) {
        // Missing 的载荷携带具体 not-found 种类，调用方据此还原错误种类。
        return Ok((LcReply::Missing, not_found_body(&error)));
    }
    let Some(failure) = RemoteFailure::from_error(&error) else {
        return Err(InboundFailure::Runtime(error));
    };
    let body = serde_json::json!({
        "error": crate::livecell::error_response::public_runtime_message(&error),
        "failure": failure,
    });
    let body = serde_json::to_vec(&body).map_err(|_| InboundFailure::Payload)?;
    Ok((
        LcReply::Inline {
            http_status: crate::livecell::error_response::runtime_status(&error).as_u16(),
            session: None,
        },
        Bytes::from(body),
    ))
}

/// owner 侧通知动作失败的种类：调用方据此还原与本地调用同一个 RuntimeError 变体。
/// 原始错误串已在 owner 侧脱敏写日志，不随回复跨节点；组件错误只在公开类别下携带 message。
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum RemoteFailure {
    ResourceLimit {
        resource: String,
        limit: usize,
    },
    InvalidResponse {
        field: String,
    },
    Entropy,
    Component {
        error: LiveErrorKind,
        message: Option<String>,
        #[serde(default, skip_serializing_if = "FieldErrors::is_empty")]
        fields: FieldErrors,
    },
    Serialization,
    OutcomeUnknown,
}

/// RuntimeError 的资源名是 `&'static str`，跨节点只能映射回已知标签。
const DELIVERY_LABELS: [&str; 6] = [
    "html bytes",
    "effect delivery bytes",
    "assets per response",
    "json nodes",
    "json depth",
    "json string",
];
const REMOTE_LABEL: &str = "notification delivery";
const REMOTE_DETAIL: &str = "failed on the livecell owner node";

impl RemoteFailure {
    pub(super) fn from_error(error: &RuntimeError) -> Option<Self> {
        Some(match error {
            RuntimeError::ResourceLimit { resource, limit } => RemoteFailure::ResourceLimit {
                resource: (*resource).to_string(),
                limit: *limit,
            },
            RuntimeError::InvalidResponse(field) => RemoteFailure::InvalidResponse {
                field: (*field).to_string(),
            },
            RuntimeError::Entropy => RemoteFailure::Entropy,
            RuntimeError::Component(error) => RemoteFailure::Component {
                error: error.kind(),
                message: error
                    .kind()
                    .is_public()
                    .then(|| error.message().to_string()),
                fields: error.fields().clone(),
            },
            RuntimeError::Serialization(_) => RemoteFailure::Serialization,
            RuntimeError::OutcomeUnknown => RemoteFailure::OutcomeUnknown,
            _ => return None,
        })
    }

    fn into_error(self) -> RuntimeError {
        let label = |name: &str| {
            DELIVERY_LABELS
                .into_iter()
                .find(|known| *known == name)
                .unwrap_or(REMOTE_LABEL)
        };
        match self {
            RemoteFailure::ResourceLimit { resource, limit } => RuntimeError::ResourceLimit {
                resource: label(resource.as_str()),
                limit,
            },
            RemoteFailure::InvalidResponse { field } => {
                RuntimeError::InvalidResponse(label(field.as_str()))
            }
            RemoteFailure::Entropy => RuntimeError::Entropy,
            RemoteFailure::Component {
                error,
                message,
                fields,
            } => RuntimeError::Component(remote_live_error(error, message, fields)),
            RemoteFailure::Serialization => RuntimeError::Serialization(REMOTE_DETAIL.into()),
            RemoteFailure::OutcomeUnknown => RuntimeError::OutcomeUnknown,
        }
    }
}

/// 按 owner 给出的 kind 重建组件错误；公开类别缺 message 时按内部错误处理。
fn remote_live_error(
    kind: LiveErrorKind,
    message: Option<String>,
    fields: FieldErrors,
) -> LiveError {
    let error = match (kind, message) {
        (LiveErrorKind::Invalid, Some(message)) => LiveError::invalid(message),
        (LiveErrorKind::Forbidden, Some(message)) => LiveError::forbidden(message),
        (LiveErrorKind::NotFound, Some(message)) => LiveError::not_found(message),
        (LiveErrorKind::Conflict, Some(message)) => LiveError::conflict(message),
        (LiveErrorKind::Unconfirmed, Some(message)) => LiveError::unconfirmed(message),
        (LiveErrorKind::Unavailable, _) => LiveError::unavailable(REMOTE_DETAIL),
        _ => LiveError::internal(REMOTE_DETAIL),
    };
    error.with_fields(fields)
}

pub(super) fn failure_from_reply(body: &[u8], context: &str) -> RuntimeError {
    #[derive(serde::Deserialize)]
    struct Reply {
        failure: RemoteFailure,
    }
    serde_json::from_slice::<Reply>(body).map_or_else(
        |_| RuntimeError::Serialization(context.into()),
        |reply| reply.failure.into_error(),
    )
}

fn not_found_body(error: &RuntimeError) -> Bytes {
    Bytes::from(format!(r#"{{"error":"{}"}}"#, not_found_label(error)))
}

fn not_found_label(error: &RuntimeError) -> &'static str {
    match error {
        RuntimeError::NotificationNotFound => "notification_not_found",
        _ => "session_not_found",
    }
}

pub(super) fn not_found_from_reply(body: &[u8]) -> RuntimeError {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .as_deref()
        .map(|label| match label {
            "notification_not_found" => RuntimeError::NotificationNotFound,
            _ => RuntimeError::SessionNotFound,
        })
        .unwrap_or(RuntimeError::SessionNotFound)
}
