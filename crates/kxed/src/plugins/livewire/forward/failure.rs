//! 入站失败的 reply 映射：owner 侧错误到 LwReply 信号的唯一换算点。

use super::wire::{ForwardWireError, LwReply};
use crate::plugins::livewire::errors;
use crate::runtime::metrics::livewire::ForwardOutcome;
use bytes::Bytes;
use kxed_fabric::AskErr;
use kxed_livewire::{MountError, RuntimeError};

/// 转发失败的两个来源：wire 编码越界与 mesh ask 失败。HTTP 状态与 metric
/// outcome 的映射只在这里发生。
pub(crate) enum ForwardFailure {
    Wire(ForwardWireError),
    Ask(AskErr),
}

impl ForwardFailure {
    pub(crate) fn outcome(&self) -> ForwardOutcome {
        match self {
            ForwardFailure::Wire(ForwardWireError::HeaderTooLarge) => {
                ForwardOutcome::HeaderTooLarge
            }
            ForwardFailure::Wire(_) => ForwardOutcome::TooLarge,
            ForwardFailure::Ask(ask) => match ask {
                AskErr::Busy | AskErr::Handler(_) | AskErr::Overloaded => ForwardOutcome::Busy,
                AskErr::Timeout => ForwardOutcome::Timeout,
                AskErr::PeerDead => ForwardOutcome::PeerDead,
                AskErr::Closed => ForwardOutcome::Closed,
                AskErr::NoRoute => ForwardOutcome::NoRoute,
                AskErr::TooLarge => ForwardOutcome::TooLarge,
                AskErr::Interrupted => ForwardOutcome::Interrupted,
            },
        }
    }

    pub(crate) fn http_status(&self) -> u16 {
        match self {
            ForwardFailure::Wire(ForwardWireError::HeaderTooLarge) => 503,
            ForwardFailure::Wire(_) => 413,
            ForwardFailure::Ask(_) => 503,
        }
    }
}

pub(crate) enum InboundFailure {
    Mount(MountError),
    Runtime(RuntimeError),
    Wire,
    Document,
    StreamGone,
    Payload,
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

impl From<&InboundFailure> for LwReply {
    fn from(error: &InboundFailure) -> Self {
        match error {
            InboundFailure::Mount(mount) => mount_reply(mount),
            InboundFailure::Runtime(runtime) => runtime_reply(runtime),
            InboundFailure::Document | InboundFailure::Payload => LwReply::Inline {
                http_status: 500,
                session: None,
            },
            InboundFailure::Wire | InboundFailure::StreamGone => LwReply::Busy,
        }
    }
}

/// owner 侧失败的 JSON body：与本地 runtime_error_response 同形，文案同样经过
/// 脱敏，接入节点原样透传即可给浏览器一个可解析的响应。
pub(crate) fn error_body(error: &InboundFailure) -> Bytes {
    let message = match error {
        InboundFailure::Mount(mount) => errors::public_mount_message(mount),
        InboundFailure::Runtime(runtime) => errors::public_runtime_message(runtime),
        InboundFailure::Document => "livewire document render failed".to_string(),
        InboundFailure::Payload => "livewire payload invalid".to_string(),
        InboundFailure::Wire => ForwardWireError::Payload.message().to_string(),
        InboundFailure::StreamGone => "livewire stream expired".to_string(),
    };
    let body = serde_json::json!({ "error": message });
    Bytes::from(serde_json::to_vec(&body).expect("Livewire inbound error JSON"))
}

fn mount_reply(error: &MountError) -> LwReply {
    match error {
        MountError::Capacity | MountError::Addressing => LwReply::Busy,
        MountError::Draining => LwReply::Draining,
        _ => LwReply::Inline {
            http_status: errors::mount_status(error).as_u16(),
            session: None,
        },
    }
}

fn runtime_reply(error: &RuntimeError) -> LwReply {
    match error {
        RuntimeError::PageNotFound | RuntimeError::SessionNotFound => LwReply::Missing,
        RuntimeError::UploadUnavailable | RuntimeError::Addressing => LwReply::Busy,
        _ => LwReply::Inline {
            http_status: errors::runtime_status(error).as_u16(),
            session: None,
        },
    }
}

impl ForwardWireError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            ForwardWireError::HeaderTooLarge => "livewire header too large",
            ForwardWireError::ReplyTooLarge => "livewire reply too large",
            ForwardWireError::Payload => "livewire payload invalid",
        }
    }
}

/// owner 侧计数的统一出口：Missing/Draining/Busy 是接入节点必须特殊处置的信号。
pub(crate) fn owner_outcome(
    outcome: &Result<(LwReply, Bytes), InboundFailure>,
) -> super::ForwardOutcome {
    match outcome {
        Ok((LwReply::Missing, _)) => super::ForwardOutcome::Missing,
        Ok((LwReply::Draining, _)) => super::ForwardOutcome::Draining,
        Ok((LwReply::Busy, _)) => super::ForwardOutcome::Busy,
        Ok(_) => super::ForwardOutcome::Ok,
        Err(_) => super::ForwardOutcome::Busy,
    }
}
