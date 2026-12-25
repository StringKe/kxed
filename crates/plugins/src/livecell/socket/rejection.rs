//! WebSocket 上以协议内回执表达的拒绝：浏览器把裸关闭帧当作断线并按退避重连，命令级拒绝与认证失效都必须先写一条回执。

use crate::livecell::error_response::REVISION_CONFLICT_CODE;
use crate::livecell::forward::command_error_body;
use bytes::Bytes;
use kxed_livecell::{ClientKind, ClientMessage, MountError, RuntimeError};

pub(crate) const UNAUTHORIZED_CODE: &str = "unauthorized";
pub(crate) const BUSY_CODE: &str = "busy";

/// 回执回显的 page、revision 与 event_id，缺一项浏览器的响应守卫就会丢弃它。
#[derive(Clone, Copy)]
pub(crate) struct Echo<'a> {
    page: &'a str,
    revision: u64,
    event_id: &'a str,
}

impl<'a> Echo<'a> {
    pub(crate) fn new(page: &'a str, revision: u64, event_id: &'a str) -> Self {
        Self {
            page,
            revision,
            event_id,
        }
    }

    pub(crate) fn page(&self) -> &'a str {
        self.page
    }

    /// 认证失效：连接随后关闭，浏览器据此派发 `livecell:unauthorized` 而不是重连。
    pub(crate) fn unauthorized(self) -> Bytes {
        command_error_body(
            self.page,
            self.revision,
            self.event_id,
            UNAUTHORIZED_CODE,
            "the livecell session is no longer authenticated",
        )
    }

    /// 只否定这一条命令、page 仍然有效的拒绝回一条命令错误，连接继续；其余错误仍关闭连接。
    /// connect 遇 Busy 时没有可用的连接可保，仍关闭并由浏览器按断线退避重连。
    pub(crate) fn rejection(self, kind: ClientKind, error: &RuntimeError) -> Option<Bytes> {
        let code = match (kind, error) {
            (ClientKind::Connect, RuntimeError::Busy { .. }) => return None,
            (_, RuntimeError::Busy { .. }) => BUSY_CODE,
            (ClientKind::Connect, RuntimeError::Revision { .. }) => REVISION_CONFLICT_CODE,
            (ClientKind::Navigate, RuntimeError::Navigation(MountError::NotFound)) => "not_found",
            (ClientKind::Navigate, RuntimeError::Forbidden) => "forbidden",
            // 目标页组件拒绝挂载时当前 page 保持原状，只否定这次导航。
            (ClientKind::Navigate, RuntimeError::Navigation(MountError::Component(live))) => {
                live.code()
            }
            _ => return None,
        };
        let message = crate::livecell::error_response::public_runtime_message(error);
        Some(command_error_body(
            self.page,
            self.revision,
            self.event_id,
            code,
            &message,
        ))
    }
}

/// 命令交给 runtime 后即被消费：拒绝回执要回显的标识必须事先留下。
pub(crate) struct Echoed {
    page: String,
    revision: u64,
    event_id: String,
    kind: ClientKind,
}

impl Echoed {
    pub(crate) fn of(message: &ClientMessage) -> Self {
        Self {
            page: message.page.clone(),
            revision: message.revision,
            event_id: message.event_id.clone(),
            kind: message.kind,
        }
    }

    pub(crate) fn rejection(&self, error: &RuntimeError) -> Option<Bytes> {
        Echo::new(&self.page, self.revision, &self.event_id).rejection(self.kind, error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(body: Bytes) -> serde_json::Value {
        serde_json::from_slice(&body).unwrap()
    }

    #[test]
    fn target_rejections_answer_the_command_and_keep_the_connection() {
        let echo = Echo::new("page-a", 4, "e2");
        let missing = RuntimeError::Navigation(MountError::NotFound);
        let body = decode(echo.rejection(ClientKind::Navigate, &missing).unwrap());
        assert_eq!(body["page"], "page-a");
        assert_eq!(body["revision"], 4);
        assert_eq!(body["event_id"], "e2");
        assert_eq!(body["error"]["code"], "not_found");
        let denied = echo.rejection(ClientKind::Navigate, &RuntimeError::Forbidden);
        assert_eq!(decode(denied.unwrap())["error"]["code"], "forbidden");
        let refused = RuntimeError::Navigation(MountError::Component(
            kxed_livecell::LiveError::forbidden("无权查看"),
        ));
        let body = decode(echo.rejection(ClientKind::Navigate, &refused).unwrap());
        assert_eq!(body["error"]["code"], "component_forbidden");
        assert_eq!(body["error"]["message"], "无权查看");
        let conflict = RuntimeError::Revision {
            expected: 5,
            actual: 4,
        };
        let body = decode(echo.rejection(ClientKind::Connect, &conflict).unwrap());
        assert_eq!(body["error"]["code"], REVISION_CONFLICT_CODE);
    }

    #[test]
    fn a_busy_command_is_answered_and_keeps_the_connection() {
        let echo = Echo::new("page-a", 4, "e2");
        let busy = RuntimeError::Busy {
            resource: "plugin task group",
        };
        for kind in [ClientKind::Event, ClientKind::Navigate] {
            let body = decode(echo.rejection(kind, &busy).unwrap());
            assert_eq!(body["event_id"], "e2");
            assert_eq!(body["revision"], 4);
            assert_eq!(body["error"]["code"], BUSY_CODE);
        }
        assert!(echo.rejection(ClientKind::Connect, &busy).is_none());
    }

    #[test]
    fn connection_level_failures_still_close_the_socket() {
        let echo = Echo::new("page-a", 4, "e2");
        assert!(
            echo.rejection(ClientKind::Navigate, &RuntimeError::Unauthorized)
                .is_none()
        );
        assert!(
            echo.rejection(ClientKind::Event, &RuntimeError::Forbidden)
                .is_none()
        );
        let body = decode(echo.unauthorized());
        assert_eq!(body["error"]["code"], UNAUTHORIZED_CODE);
        assert_eq!(body["event_id"], "e2");
    }
}
