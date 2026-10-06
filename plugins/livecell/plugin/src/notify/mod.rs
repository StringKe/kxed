//! session 扇出（notify / notification_action）的跨节点转发：owner 侧执行
//! engine 调用并回执，应用侧按 Pinned tag 单跳 ask 归属节点。

use super::forward::{
    effect_from_value, effect_to_value, InboundFailure, LcNotificationAction, LcNotify, LcOp,
    LcReply, LivecellForward, LC_INLINE_BYTES,
};
use super::placement::Locality;
use bytes::Bytes;
use kxed_livecell::{Effect, LivecellRuntime, NotificationRecord, RuntimeError, Viewer};
use remote::{failure_from_reply, not_found_from_reply, owner_failure};
use std::sync::Arc;

mod remote;

/// owner 侧 session 扇出的 ask 入口：Notify 执行 engine notify 并回传生成的
/// NotificationRecord；NotificationAction 执行 engine notification_action 并回传 Effect。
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
    let message = peer_message(request.message);
    match runtime.notify(&request.session, request.level, message) {
        Ok(notification) => {
            let body = serde_json::json!({
                "id": notification.id,
                "level": notification.level,
                "message": notification.message,
                "read": notification.read,
            });
            let body = serde_json::to_vec(&body).map_err(|_| InboundFailure::Payload)?;
            Ok(inline_ok(body))
        }
        Err(error) => owner_failure(error),
    }
}

/// 富通知的图标与动作由发送节点剥掉本进程验不过的片段后转来，owner 对通过结构检查的片段
/// 重新封印，否则 owner 渲染时按进程本地封印丢掉它们。
#[cfg(feature = "sdui")]
fn peer_message(message: String) -> String {
    use kxed_livecell_sdui::notification::reseal_peer_html;
    let (message, refused) = reseal_peer_html(&message, |fragment| {
        crate::fanout::check_markup(fragment).is_ok()
    });
    if refused > 0 {
        tracing::warn!(target: "kxed::livecell", refused, "forwarded notification HTML failed the markup check and was dropped");
    }
    message
}

#[cfg(not(feature = "sdui"))]
fn peer_message(message: String) -> String {
    message
}

#[cfg(feature = "sdui")]
fn outbound_message(message: String) -> String {
    kxed_livecell_sdui::notification::strip_unsealed_html(&message)
}

#[cfg(not(feature = "sdui"))]
fn outbound_message(message: String) -> String {
    message
}

fn inline_ok(body: Vec<u8>) -> (LcReply, Bytes) {
    let reply = LcReply::Inline {
        http_status: 200,
        session: None,
    };
    (reply, Bytes::from(body))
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
        Ok(effect) => effect_reply(&effect),
        Err(error) => owner_failure(error),
    }
}

/// 动作已在 owner 提交：回复放不进单帧时只能如实报结果未知，不能退化成可重试的 Addressing。
fn effect_reply(effect: &Effect) -> Result<(LcReply, Bytes), InboundFailure> {
    let effect = effect_to_value(effect).map_err(|_| InboundFailure::Payload)?;
    let body = serde_json::to_vec(&effect).map_err(|_| InboundFailure::Payload)?;
    if body.len() > LC_INLINE_BYTES {
        return owner_failure(RuntimeError::OutcomeUnknown);
    }
    Ok(inline_ok(body))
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
    ) -> Result<NotificationRecord, RuntimeError> {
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
                    message: outbound_message(message.into()),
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
                forward.record_socket_reply(LcOp::Notify, &asked);
                match asked {
                    Ok((
                        LcReply::Inline {
                            http_status: 200, ..
                        },
                        body,
                    )) => notification_from_reply(&body)
                        .ok_or(RuntimeError::Serialization("livecell notify reply".into())),
                    Ok((LcReply::Inline { .. }, body)) => {
                        Err(failure_from_reply(&body, "livecell notify reply"))
                    }
                    Ok((LcReply::Missing, body)) => Err(not_found_from_reply(&body)),
                    Ok((LcReply::Busy | LcReply::Draining, _)) => Err(RuntimeError::Addressing),
                    Ok(_) => Err(RuntimeError::Serialization("livecell notify reply".into())),
                    Err(failure) => Err(failure.runtime_error()),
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
                forward.record_socket_reply(LcOp::NotificationAction, &asked);
                match asked {
                    Ok((
                        LcReply::Inline {
                            http_status: 200, ..
                        },
                        body,
                    )) => effect_from_reply(&body),
                    Ok((LcReply::Inline { .. }, body)) => Err(failure_from_reply(
                        &body,
                        "livecell notification action reply",
                    )),
                    Ok((LcReply::Missing, body)) => Err(not_found_from_reply(&body)),
                    Ok((LcReply::Busy | LcReply::Draining, _)) => Err(RuntimeError::Addressing),
                    Ok(_) => Err(RuntimeError::Serialization(
                        "livecell notification action reply".into(),
                    )),
                    Err(failure) => Err(failure.runtime_error()),
                }
            }
        }
    }
}

fn notification_from_reply(body: &[u8]) -> Option<NotificationRecord> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    Some(NotificationRecord {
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

#[cfg(test)]
mod tests;
