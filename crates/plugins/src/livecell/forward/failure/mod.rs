//! 入站失败的 reply 映射：owner 侧错误到 LcReply 信号的唯一换算点。

use super::wire::{ForwardWireError, LcMessage, LcOp, LcReply};
use crate::livecell::error_response;
use crate::livecell::mesh::MeshAskError;
use crate::livecell::metrics::ForwardOutcome;
use bytes::Bytes;
use kxed_core::http::StatusCode;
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

    /// 回复已在 owner 生成、分块拉回失败：写命令已经执行，按结果未知处置；只读命令仍可重试。
    pub(crate) fn after_reply(self, write: bool) -> Self {
        match self {
            ForwardFailure::Ask(error) if write => ForwardFailure::Unsettled(error),
            other => other,
        }
    }

    pub(crate) fn outcome(&self) -> ForwardOutcome {
        match self {
            ForwardFailure::Wire(ForwardWireError::HeaderTooLarge) => {
                ForwardOutcome::HeaderTooLarge
            }
            // 协议版本不匹配或帧头损坏都不是载荷过大，按 Busy 退避，滚动更新收敛后自动恢复。
            ForwardFailure::Wire(
                ForwardWireError::VersionMismatch | ForwardWireError::Malformed,
            ) => ForwardOutcome::Busy,
            ForwardFailure::Wire(ForwardWireError::ReplyTooLarge | ForwardWireError::Payload) => {
                ForwardOutcome::TooLarge
            }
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
            ForwardFailure::Wire(
                ForwardWireError::HeaderTooLarge
                | ForwardWireError::VersionMismatch
                | ForwardWireError::Malformed,
            ) => 503,
            ForwardFailure::Wire(ForwardWireError::ReplyTooLarge | ForwardWireError::Payload) => {
                413
            }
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

/// owner 侧失败的 JSON body：与本地 runtime_error_response 同形，文案经过脱敏，接入节点原样透传即可给浏览器可解析的响应。
pub(crate) fn error_body(error: &InboundFailure) -> Bytes {
    error_body_in(error_response::redaction_window(), error)
}

fn error_body_in(warnings: &kxed_livecell::WarnWindow, error: &InboundFailure) -> Bytes {
    let message = match error {
        InboundFailure::Mount(mount) => error_response::public_mount_message_in(warnings, mount),
        InboundFailure::Runtime(runtime) => {
            error_response::public_runtime_message_in(warnings, runtime)
        }
        InboundFailure::Document(document) => {
            error_response::public_document_message_in(warnings, document)
        }
        InboundFailure::Payload => "livecell payload invalid".to_string(),
        InboundFailure::Wire => ForwardWireError::Payload.message().to_string(),
        InboundFailure::StreamGone => "livecell stream expired".to_string(),
        InboundFailure::Undelivered => "livecell reply undelivered".to_string(),
    };
    let (status, code, live) = match error {
        InboundFailure::Mount(mount) => (
            error_response::mount_status(mount),
            None,
            match mount {
                MountError::Component(live) => Some(live),
                _ => None,
            },
        ),
        InboundFailure::Runtime(runtime) => (
            error_response::runtime_status(runtime),
            error_response::runtime_code(runtime),
            error_response::runtime_live_error(runtime),
        ),
        InboundFailure::Document(_) | InboundFailure::Payload => {
            (StatusCode::INTERNAL_SERVER_ERROR, None, None)
        }
        InboundFailure::Wire | InboundFailure::StreamGone => {
            (StatusCode::SERVICE_UNAVAILABLE, None, None)
        }
        InboundFailure::Undelivered => (StatusCode::CONFLICT, None, None),
    };
    Bytes::from(error_response::error_body(
        status,
        message,
        code.as_deref(),
        live,
    ))
}

fn mount_reply(error: &MountError) -> LcReply {
    match error {
        MountError::Capacity | MountError::Addressing | MountError::Timeout => LcReply::Busy,
        MountError::Component(live) if live.kind().is_retryable() => LcReply::Busy,
        MountError::Draining => LcReply::Draining,
        _ => LcReply::Inline {
            http_status: error_response::mount_status(error).as_u16(),
            session: None,
        },
    }
}

fn runtime_reply(error: &RuntimeError) -> LcReply {
    match error {
        RuntimeError::PageNotFound | RuntimeError::SessionNotFound => LcReply::Missing,
        RuntimeError::Addressing | RuntimeError::Busy { .. } => LcReply::Busy,
        RuntimeError::Navigation(
            mount @ (MountError::Capacity
            | MountError::Draining
            | MountError::Addressing
            | MountError::Timeout),
        ) => mount_reply(mount),
        RuntimeError::Navigation(mount @ MountError::Component(live))
            if live.kind().is_retryable() =>
        {
            mount_reply(mount)
        }
        // 组件的依赖故障只来自只读 query 与授权：重发安全，与 mount 一样按 Busy 退避。
        RuntimeError::Component(live) if live.kind().is_retryable() => LcReply::Busy,
        _ => LcReply::Inline {
            http_status: error_response::runtime_status(error).as_u16(),
            session: None,
        },
    }
}

impl ForwardWireError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            ForwardWireError::HeaderTooLarge => "livecell header too large",
            ForwardWireError::VersionMismatch => "livecell wire version mismatch",
            ForwardWireError::Malformed => "livecell header malformed",
            ForwardWireError::ReplyTooLarge => "livecell reply too large",
            ForwardWireError::Payload => "livecell payload invalid",
        }
    }
}

/// 接入侧与 owner 侧共用的归类：Inline 与 Stream 都表示转发已完成，owner 给出的 4xx/5xx 是业务结论而不是转发失败；Missing/Draining/Busy 是需要特殊处置的信号。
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
mod tests;
