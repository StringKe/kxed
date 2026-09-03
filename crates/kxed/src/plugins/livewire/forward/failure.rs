//! 入站失败的 reply 映射：owner 侧错误到 LwReply 信号的唯一换算点。

use super::wire::{ForwardWireError, LwReply};
use crate::plugins::livewire::errors;
use bytes::Bytes;
use kxed_livewire::{MountError, RuntimeError};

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

impl From<InboundFailure> for LwReply {
    fn from(error: InboundFailure) -> Self {
        match error {
            InboundFailure::Mount(ref mount) => mount_reply(mount),
            InboundFailure::Runtime(ref runtime) => runtime_reply(runtime),
            InboundFailure::Document | InboundFailure::Payload => LwReply::Inline {
                http_status: 500,
                session: None,
            },
            InboundFailure::Wire | InboundFailure::StreamGone => LwReply::Busy,
        }
    }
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
