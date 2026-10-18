//! 应用侧的会话转交：`LivecellRuntime::notify` 与 `notification_action` 先问这里，
//! 按 Pinned tag 判定归属，Local 交回 engine 就地执行，Foreign 单跳 ask owner，Gone/Unsettled 回 SessionNotFound。

use super::remote::{failure_from_reply, not_found_from_reply};
use crate::forward::{
    effect_from_value, LcNotificationAction, LcNotify, LcOp, LcReply, LivecellForward,
};
use crate::mesh::OwnerId;
use crate::placement::Locality;
use bytes::Bytes;
use kxed_livecell::{
    Effect, NotificationRecord, RuntimeError, SessionFuture, SessionRelay, Viewer,
};
use std::sync::Arc;

pub(crate) struct ForwardedSessions {
    forward: Arc<LivecellForward>,
}

impl ForwardedSessions {
    pub(crate) fn new(forward: Arc<LivecellForward>) -> Self {
        Self { forward }
    }

    /// `None` 表示本进程持有，engine 就地执行。
    fn owner(&self, session: &str) -> Option<Result<OwnerId, RuntimeError>> {
        match self.forward.locate(session) {
            Locality::Local => None,
            Locality::Gone | Locality::Unsettled => Some(Err(RuntimeError::SessionNotFound)),
            Locality::Foreign(node) => Some(Ok(node)),
        }
    }
}

impl SessionRelay for ForwardedSessions {
    fn notify(
        &self,
        session: &str,
        level: &str,
        message: &str,
    ) -> Option<SessionFuture<NotificationRecord>> {
        let owner = self.owner(session)?;
        let request = LcNotify {
            session: session.to_string(),
            level: level.to_string(),
            message: outbound_message(message.to_string()),
        };
        let forward = self.forward.clone();
        Some(Box::pin(async move {
            let payload = serde_json::to_vec(&request)
                .map_err(|_| RuntimeError::Serialization("livecell notify request".into()))?;
            let asked = forward
                .ask_owner(
                    owner?,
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
        }))
    }

    fn notification_action(
        &self,
        session: &str,
        page: &str,
        id: &str,
        close: bool,
    ) -> Option<SessionFuture<Effect>> {
        let owner = self.owner(session)?;
        let request = LcNotificationAction {
            session: session.to_string(),
            page: page.to_string(),
            id: id.to_string(),
            close,
        };
        let forward = self.forward.clone();
        Some(Box::pin(async move {
            let payload = serde_json::to_vec(&request).map_err(|_| {
                RuntimeError::Serialization("livecell notification action request".into())
            })?;
            let asked = forward
                .ask_owner(
                    owner?,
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
        }))
    }
}

#[cfg(feature = "sdui")]
pub(super) fn outbound_message(message: String) -> String {
    kxed_livecell_sdui::notification::strip_unsealed_html(&message)
}

#[cfg(not(feature = "sdui"))]
pub(super) fn outbound_message(message: String) -> String {
    message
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

pub(super) fn effect_from_reply(body: &[u8]) -> Result<Effect, RuntimeError> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|_| RuntimeError::Serialization("livecell notification action reply".into()))?;
    effect_from_value(value)
        .map_err(|_| RuntimeError::Serialization("livecell notification action reply".into()))
}
