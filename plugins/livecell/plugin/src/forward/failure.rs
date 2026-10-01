//! 入站失败的 reply 映射：owner 侧错误到 LcReply 信号的唯一换算点。

use super::wire::{ForwardWireError, LcMessage, LcOp, LcReply};
use crate::errors;
use crate::mesh::MeshAskError;
use crate::metrics::ForwardOutcome;
use bytes::Bytes;
use kxed_livecell::{ClientKind, DocumentError, MountError, RuntimeError};

/// 转发失败的来源：wire 编码越界、mesh ask 失败，以及写命令发出后等不到回执。
/// HTTP 状态与 metric outcome 的映射只在这里发生。
pub(crate) enum ForwardFailure {
    Wire(ForwardWireError),
    Ask(MeshAskError),
    /// 写命令的 ask 已发出后超时或中断：owner 可能已经执行，结果未知。
    Unsettled(MeshAskError),
}

impl ForwardFailure {
    /// 只读 QUERY、首屏与票据申请重发安全，保持可重试的 Ask；其余命令与 UploadCommit 归为结果未知。
    pub(crate) fn settle(self, op: LcOp, payload: &[u8]) -> Self {
        match self {
            ForwardFailure::Ask(error @ (MeshAskError::Timeout | MeshAskError::Interrupted))
                if may_execute(op, payload) =>
            {
                ForwardFailure::Unsettled(error)
            }
            other => other,
        }
    }

    pub(crate) fn outcome(&self) -> ForwardOutcome {
        match self {
            ForwardFailure::Wire(ForwardWireError::HeaderTooLarge) => {
                ForwardOutcome::HeaderTooLarge
            }
            ForwardFailure::Wire(_) => ForwardOutcome::TooLarge,
            ForwardFailure::Ask(ask) | ForwardFailure::Unsettled(ask) => match ask {
                MeshAskError::Busy => ForwardOutcome::Busy,
                MeshAskError::Timeout => ForwardOutcome::Timeout,
                MeshAskError::PeerDead => ForwardOutcome::PeerDead,
                MeshAskError::Closed => ForwardOutcome::Closed,
                MeshAskError::NoRoute => ForwardOutcome::NoRoute,
                MeshAskError::TooLarge => ForwardOutcome::TooLarge,
                MeshAskError::Interrupted => ForwardOutcome::Interrupted,
            },
        }
    }

    /// Closed 证明请求没有到达 owner 的 handler 且 owner 已停止收发，接入节点按 Draining 处置。
    pub(crate) fn owner_stopped(&self) -> bool {
        matches!(self, ForwardFailure::Ask(MeshAskError::Closed))
    }

    /// Timeout 与 Interrupted 时请求可能已在 owner 执行，只有确知没有执行的失败才能回可重试的 Addressing。
    pub(crate) fn runtime_error(&self) -> RuntimeError {
        match self {
            ForwardFailure::Ask(MeshAskError::Timeout | MeshAskError::Interrupted)
            | ForwardFailure::Unsettled(_) => RuntimeError::OutcomeUnknown,
            _ => RuntimeError::Addressing,
        }
    }

    pub(crate) fn http_status(&self) -> u16 {
        match self {
            ForwardFailure::Wire(ForwardWireError::HeaderTooLarge) => 503,
            ForwardFailure::Wire(_) => 413,
            ForwardFailure::Ask(_) => 503,
            // 与 owner 侧 Undelivered 同为 409：浏览器按 revision 分叉重挂，不当成执行前被拒而重发。
            ForwardFailure::Unsettled(_) => 409,
        }
    }
}

fn may_execute(op: LcOp, payload: &[u8]) -> bool {
    match op {
        LcOp::UploadCommit => true,
        LcOp::Message => !query_message(payload),
        _ => false,
    }
}

fn query_message(payload: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Probe {
        kind: ClientKind,
    }
    serde_json::from_slice::<LcMessage>(payload)
        .ok()
        .and_then(|message| serde_json::from_str::<Probe>(message.body.get()).ok())
        .is_some_and(|probe| probe.kind == ClientKind::Query)
}

pub(crate) enum InboundFailure {
    Mount(MountError),
    Runtime(RuntimeError),
    Wire,
    Document(DocumentError),
    StreamGone,
    Payload,
    /// 写命令已在 owner 生效，回复却放不进暂存表。
    Undelivered,
}

impl From<MountError> for InboundFailure {
    fn from(error: MountError) -> Self {
        InboundFailure::Mount(error)
    }
}

impl From<RuntimeError> for InboundFailure {
    fn from(error: RuntimeError) -> Self {
        InboundFailure::Runtime(error)
    }
}

impl From<ForwardWireError> for InboundFailure {
    fn from(_: ForwardWireError) -> Self {
        InboundFailure::Wire
    }
}

impl From<&InboundFailure> for LcReply {
    fn from(error: &InboundFailure) -> Self {
        match error {
            InboundFailure::Mount(mount) => mount_reply(mount),
            InboundFailure::Runtime(runtime) => runtime_reply(runtime),
            InboundFailure::Document(_) | InboundFailure::Payload => LcReply::Inline {
                http_status: 500,
                session: None,
            },
            InboundFailure::Wire | InboundFailure::StreamGone => LcReply::Busy,
            // 409 让浏览器按 revision 分叉重挂，而不是把已生效的命令当成执行前被拒。
            InboundFailure::Undelivered => LcReply::Inline {
                http_status: 409,
                session: None,
            },
        }
    }
}

/// owner 侧失败的 JSON body：与本地 runtime_error_response 同形，文案同样经过
/// 脱敏，接入节点原样透传即可给浏览器一个可解析的响应。
pub(crate) fn error_body(error: &InboundFailure) -> Bytes {
    let message = match error {
        InboundFailure::Mount(mount) => errors::public_mount_message(mount),
        InboundFailure::Runtime(runtime) => errors::public_runtime_message(runtime),
        InboundFailure::Document(document) => errors::public_document_message(document),
        InboundFailure::Payload => "livecell payload invalid".to_string(),
        InboundFailure::Wire => ForwardWireError::Payload.message().to_string(),
        InboundFailure::StreamGone => "livecell stream expired".to_string(),
        InboundFailure::Undelivered => "livecell reply undelivered".to_string(),
    };
    let body = serde_json::json!({ "error": message });
    Bytes::from(serde_json::to_vec(&body).expect("Livecell inbound error JSON"))
}

fn mount_reply(error: &MountError) -> LcReply {
    match error {
        MountError::Capacity
        | MountError::Addressing
        | MountError::Timeout
        | MountError::Unavailable(_) => LcReply::Busy,
        MountError::Draining => LcReply::Draining,
        _ => LcReply::Inline {
            http_status: errors::mount_status(error).as_u16(),
            session: None,
        },
    }
}

fn runtime_reply(error: &RuntimeError) -> LcReply {
    match error {
        RuntimeError::PageNotFound | RuntimeError::SessionNotFound => LcReply::Missing,
        RuntimeError::UploadUnavailable | RuntimeError::Addressing | RuntimeError::Busy { .. } => {
            LcReply::Busy
        }
        RuntimeError::Navigation(
            mount @ (MountError::Capacity
            | MountError::Draining
            | MountError::Addressing
            | MountError::Timeout
            | MountError::Unavailable(_)),
        ) => mount_reply(mount),
        _ => LcReply::Inline {
            http_status: errors::runtime_status(error).as_u16(),
            session: None,
        },
    }
}

impl ForwardWireError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            ForwardWireError::HeaderTooLarge => "livecell header too large",
            ForwardWireError::ReplyTooLarge => "livecell reply too large",
            ForwardWireError::Payload => "livecell payload invalid",
        }
    }
}

/// 接入侧与 owner 侧共用的归类：Inline 与 Stream 都表示转发已完成，owner 给出的
/// 4xx/5xx 是业务结论而不是转发失败；Missing/Draining/Busy 是需要特殊处置的信号。
pub(crate) fn reply_outcome(reply: &LcReply) -> ForwardOutcome {
    match reply {
        LcReply::Missing => ForwardOutcome::Missing,
        LcReply::Draining => ForwardOutcome::Draining,
        LcReply::Busy => ForwardOutcome::Busy,
        LcReply::Inline { .. } | LcReply::Stream { .. } => ForwardOutcome::Ok,
    }
}

/// owner 侧按实际回给接入节点的 LcReply 计数，失败先经同一张换算表。
pub(crate) fn owner_outcome(outcome: &Result<(LcReply, Bytes), InboundFailure>) -> ForwardOutcome {
    match outcome {
        Ok((reply, _)) => reply_outcome(reply),
        Err(error) => reply_outcome(&LcReply::from(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    #[derive(Clone, Default)]
    struct Warnings(Arc<Mutex<Vec<String>>>);

    impl Visit for Warnings {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            let entry = format!("{}={value:?}", field.name());
            self.0.lock().unwrap().push(entry);
        }
    }

    impl Subscriber for Warnings {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            *metadata.level() == tracing::Level::WARN
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            event.record(&mut self.clone());
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    #[test]
    fn only_undelivered_ask_failures_are_reported_as_retryable_addressing() {
        for unknown in [MeshAskError::Timeout, MeshAskError::Interrupted] {
            assert_eq!(
                ForwardFailure::Ask(unknown).runtime_error(),
                RuntimeError::OutcomeUnknown
            );
        }
        for undelivered in [
            MeshAskError::NoRoute,
            MeshAskError::PeerDead,
            MeshAskError::Busy,
            MeshAskError::Closed,
        ] {
            assert_eq!(
                ForwardFailure::Ask(undelivered).runtime_error(),
                RuntimeError::Addressing
            );
        }
    }

    fn message(kind: &str) -> Vec<u8> {
        format!(r#"{{"session":null,"body":{{"kind":"{kind}","page":"p"}}}}"#).into_bytes()
    }

    #[test]
    fn a_write_that_may_have_executed_answers_409_and_retry_safe_failures_stay_503() {
        let event = message("event");
        let query = message("query");
        for unknown in [MeshAskError::Timeout, MeshAskError::Interrupted] {
            for (op, payload) in [
                (LcOp::Message, event.as_slice()),
                (LcOp::Message, b"not json".as_slice()),
                (LcOp::UploadCommit, b"{}".as_slice()),
            ] {
                let failure = ForwardFailure::Ask(unknown).settle(op, payload);
                assert_eq!(failure.http_status(), 409, "{op:?} {unknown:?}");
                assert_eq!(failure.runtime_error(), RuntimeError::OutcomeUnknown);
                assert_eq!(failure.outcome(), ForwardFailure::Ask(unknown).outcome());
            }
            for (op, payload) in [
                (LcOp::Message, query.as_slice()),
                (LcOp::Render, b"{}".as_slice()),
                (LcOp::UploadAuth, b"{}".as_slice()),
            ] {
                let failure = ForwardFailure::Ask(unknown).settle(op, payload);
                assert_eq!(failure.http_status(), 503, "{op:?} {unknown:?}");
            }
        }
        for undelivered in [
            MeshAskError::NoRoute,
            MeshAskError::PeerDead,
            MeshAskError::Busy,
            MeshAskError::Closed,
        ] {
            let failure = ForwardFailure::Ask(undelivered).settle(LcOp::Message, &event);
            assert_eq!(failure.http_status(), 503, "{undelivered:?}");
            assert_eq!(failure.runtime_error(), RuntimeError::Addressing);
        }
    }

    #[test]
    fn an_owner_side_document_failure_logs_its_cause_but_answers_with_the_fixed_text() {
        let warnings = Warnings::default();
        let body = tracing::subscriber::with_default(warnings.clone(), || {
            error_body(&InboundFailure::Document(DocumentError::InvalidTag(
                "bad tag".to_string(),
            )))
        });
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert_eq!(body, r#"{"error":"livecell document render failed"}"#);
        let logged = warnings.0.lock().unwrap().join(" ");
        assert!(logged.contains("bad tag"), "{logged}");
    }
}
