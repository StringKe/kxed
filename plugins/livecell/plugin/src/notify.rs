//! session 扇出（notify / notification_action）的跨节点转发：owner 侧执行
//! engine 调用并回执，应用侧按 Pinned tag 单跳 ask 归属节点。

use super::forward::{
    effect_from_value, effect_to_value, InboundFailure, LcNotificationAction, LcNotify, LcOp,
    LcReply, LivecellForward,
};
use super::placement::Locality;
use bytes::Bytes;
use kxed_livecell::{Effect, LivecellRuntime, Notification, RuntimeError, Viewer};
use std::sync::Arc;

/// owner 侧 session 扇出的 ask 入口：Notify 执行 engine notify 并回传生成的
/// Notification；NotificationAction 执行 engine notification_action 并回传 Effect。
pub(crate) async fn session_reply(
    runtime: &LivecellRuntime,
    op: LcOp,
    payload: &[u8],
) -> Result<(LcReply, Bytes), InboundFailure> {
    match op {
        LcOp::Notify => notify_reply(runtime, payload).await,
        _ => notification_action_reply(runtime, payload).await,
    }
}

async fn notify_reply(
    runtime: &LivecellRuntime,
    payload: &[u8],
) -> Result<(LcReply, Bytes), InboundFailure> {
    let request: LcNotify = serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
    match runtime.notify(&request.session, request.level, request.message) {
        Ok(notification) => {
            let body = serde_json::json!({
                "id": notification.id,
                "level": notification.level,
                "message": notification.message,
                "read": notification.read,
            });
            let body = serde_json::to_vec(&body).map_err(|_| InboundFailure::Payload)?;
            Ok((
                LcReply::Inline {
                    http_status: 200,
                    session: None,
                },
                Bytes::from(body),
            ))
        }
        Err(error @ (RuntimeError::SessionNotFound | RuntimeError::NotificationNotFound)) => {
            // Missing 的载荷携带具体 not-found 种类，调用方据此还原错误种类。
            Ok((LcReply::Missing, not_found_body(&error)))
        }
        Err(error) => Err(InboundFailure::Runtime(error)),
    }
}

async fn notification_action_reply(
    runtime: &LivecellRuntime,
    payload: &[u8],
) -> Result<(LcReply, Bytes), InboundFailure> {
    let request: LcNotificationAction =
        serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
    let action =
        runtime.notification_action(&request.session, &request.page, &request.id, request.close);
    match action {
        Ok(effect) => {
            let effect = effect_to_value(&effect).map_err(|_| InboundFailure::Payload)?;
            let body = serde_json::to_vec(&effect).map_err(|_| InboundFailure::Payload)?;
            Ok((
                LcReply::Inline {
                    http_status: 200,
                    session: None,
                },
                Bytes::from(body),
            ))
        }
        Err(error @ (RuntimeError::SessionNotFound | RuntimeError::NotificationNotFound)) => {
            Ok((LcReply::Missing, not_found_body(&error)))
        }
        Err(error) => Err(InboundFailure::Runtime(error)),
    }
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

fn not_found_from_reply(body: &[u8]) -> RuntimeError {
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

/// 应用侧的 session 扇出入口：按 Pinned tag 判定归属，Local 直调 engine，
/// Foreign 单跳 ask owner，Gone/Unsettled 保持既有 SessionNotFound 语义。
/// forward 关闭（N=1）时每个方法就是对应的 engine 本地调用。
pub struct LivecellFanout {
    runtime: Arc<LivecellRuntime>,
    forward: Option<Arc<LivecellForward>>,
}

impl LivecellFanout {
    pub(crate) fn new(
        runtime: Arc<LivecellRuntime>,
        forward: Option<Arc<LivecellForward>>,
    ) -> Self {
        Self { runtime, forward }
    }

    pub async fn notify(
        &self,
        session: &str,
        level: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<Notification, RuntimeError> {
        let Some(forward) = &self.forward else {
            return self.runtime.notify(session, level, message);
        };
        match forward.locate(session) {
            Locality::Local => self.runtime.notify(session, level, message),
            Locality::Gone | Locality::Unsettled => Err(RuntimeError::SessionNotFound),
            Locality::Foreign(node) => {
                let request = LcNotify {
                    session: session.to_string(),
                    level: level.into(),
                    message: message.into(),
                };
                let payload = serde_json::to_vec(&request)
                    .map_err(|_| RuntimeError::Serialization("livecell notify request".into()))?;
                let asked = forward
                    .ask_owner(
                        node,
                        LcOp::Notify,
                        &Viewer::anonymous(),
                        Bytes::from(payload),
                    )
                    .await;
                match asked {
                    Ok((
                        LcReply::Inline {
                            http_status: 200, ..
                        },
                        body,
                    )) => {
                        forward.record_ok(LcOp::Notify);
                        notification_from_reply(&body)
                            .ok_or(RuntimeError::Serialization("livecell notify reply".into()))
                    }
                    Ok((LcReply::Missing, body)) => Err(not_found_from_reply(&body)),
                    Ok((LcReply::Busy | LcReply::Draining, _)) => Err(RuntimeError::Addressing),
                    Ok(_) => Err(RuntimeError::Serialization("livecell notify reply".into())),
                    Err(failure) => {
                        forward.record_failure(LcOp::Notify, &failure);
                        Err(RuntimeError::Addressing)
                    }
                }
            }
        }
    }

    pub async fn notification_action(
        &self,
        session: &str,
        page: &str,
        id: &str,
        close: bool,
    ) -> Result<Effect, RuntimeError> {
        let Some(forward) = &self.forward else {
            return self.runtime.notification_action(session, page, id, close);
        };
        match forward.locate(session) {
            Locality::Local => self.runtime.notification_action(session, page, id, close),
            Locality::Gone | Locality::Unsettled => Err(RuntimeError::SessionNotFound),
            Locality::Foreign(node) => {
                let request = LcNotificationAction {
                    session: session.to_string(),
                    page: page.to_string(),
                    id: id.to_string(),
                    close,
                };
                let payload = serde_json::to_vec(&request).map_err(|_| {
                    RuntimeError::Serialization("livecell notification action request".into())
                })?;
                let asked = forward
                    .ask_owner(
                        node,
                        LcOp::NotificationAction,
                        &Viewer::anonymous(),
                        Bytes::from(payload),
                    )
                    .await;
                match asked {
                    Ok((
                        LcReply::Inline {
                            http_status: 200, ..
                        },
                        body,
                    )) => {
                        forward.record_ok(LcOp::NotificationAction);
                        effect_from_reply(&body)
                    }
                    Ok((LcReply::Missing, body)) => Err(not_found_from_reply(&body)),
                    Ok((LcReply::Busy | LcReply::Draining, _)) => Err(RuntimeError::Addressing),
                    Ok(_) => Err(RuntimeError::Serialization(
                        "livecell notification action reply".into(),
                    )),
                    Err(failure) => {
                        forward.record_failure(LcOp::NotificationAction, &failure);
                        Err(RuntimeError::Addressing)
                    }
                }
            }
        }
    }
}

fn notification_from_reply(body: &[u8]) -> Option<Notification> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    Some(Notification {
        id: value.get("id")?.as_str()?.to_string(),
        level: value.get("level")?.as_str()?.to_string(),
        message: value.get("message")?.as_str()?.to_string(),
        read: value.get("read")?.as_bool()?,
    })
}

fn effect_from_reply(body: &[u8]) -> Result<Effect, RuntimeError> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|_| RuntimeError::Serialization("livecell notification action reply".into()))?;
    effect_from_value(value)
        .map_err(|_| RuntimeError::Serialization("livecell notification action reply".into()))
}
