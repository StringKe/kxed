//! 指标标签的封闭集合：/metrics 只渲染这里列出的取值，零值序列因此稳定存在。

use kxed_livecell::{MountError, RuntimeError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ForwardOp {
    Render,
    Message,
    Connect,
    Detach,
    UploadAuth,
    UploadCommit,
    UploadRelease,
    Notify,
    NotificationAction,
    Relay,
    Fetch,
}

impl ForwardOp {
    pub(crate) const ALL: [ForwardOp; 11] = [
        ForwardOp::Render,
        ForwardOp::Message,
        ForwardOp::Connect,
        ForwardOp::Detach,
        ForwardOp::UploadAuth,
        ForwardOp::UploadCommit,
        ForwardOp::UploadRelease,
        ForwardOp::Notify,
        ForwardOp::NotificationAction,
        ForwardOp::Relay,
        ForwardOp::Fetch,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ForwardOp::Render => "render",
            ForwardOp::Message => "message",
            ForwardOp::Connect => "connect",
            ForwardOp::Detach => "detach",
            ForwardOp::UploadAuth => "upload_auth",
            ForwardOp::UploadCommit => "upload_commit",
            ForwardOp::UploadRelease => "upload_release",
            ForwardOp::Notify => "notify",
            ForwardOp::NotificationAction => "notification_action",
            ForwardOp::Relay => "relay",
            ForwardOp::Fetch => "fetch",
        }
    }

    pub(super) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|op| *op == self)
            .expect("known op")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ForwardOutcome {
    Ok,
    Missing,
    Draining,
    Busy,
    Timeout,
    PeerDead,
    Closed,
    NoRoute,
    TooLarge,
    HeaderTooLarge,
    Overloaded,
    Interrupted,
}

impl ForwardOutcome {
    pub(crate) const ALL: [ForwardOutcome; 12] = [
        ForwardOutcome::Ok,
        ForwardOutcome::Missing,
        ForwardOutcome::Draining,
        ForwardOutcome::Busy,
        ForwardOutcome::Timeout,
        ForwardOutcome::PeerDead,
        ForwardOutcome::Closed,
        ForwardOutcome::NoRoute,
        ForwardOutcome::TooLarge,
        ForwardOutcome::HeaderTooLarge,
        ForwardOutcome::Overloaded,
        ForwardOutcome::Interrupted,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ForwardOutcome::Ok => "ok",
            ForwardOutcome::Missing => "missing",
            ForwardOutcome::Draining => "draining",
            ForwardOutcome::Busy => "busy",
            ForwardOutcome::Timeout => "timeout",
            ForwardOutcome::PeerDead => "peer_dead",
            ForwardOutcome::Closed => "closed",
            ForwardOutcome::NoRoute => "no_route",
            ForwardOutcome::TooLarge => "too_large",
            ForwardOutcome::HeaderTooLarge => "header_too_large",
            ForwardOutcome::Overloaded => "overloaded",
            ForwardOutcome::Interrupted => "interrupted",
        }
    }

    pub(super) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|outcome| *outcome == self)
            .expect("known outcome")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemountOutcome {
    Ok,
    Invalid,
    Capacity,
    SessionForked,
}

impl RemountOutcome {
    pub(super) const ALL: [RemountOutcome; 4] = [
        RemountOutcome::Ok,
        RemountOutcome::Invalid,
        RemountOutcome::Capacity,
        RemountOutcome::SessionForked,
    ];

    /// 接入节点本地重挂与 owner 侧转发重挂共用同一换算，两侧计数才可相加。
    pub(crate) fn of_error(error: &RuntimeError) -> Self {
        match error {
            RuntimeError::ResourceLimit { .. } | RuntimeError::Navigation(MountError::Capacity) => {
                RemountOutcome::Capacity
            }
            _ => RemountOutcome::Invalid,
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            RemountOutcome::Ok => "ok",
            RemountOutcome::Invalid => "invalid",
            RemountOutcome::Capacity => "capacity",
            RemountOutcome::SessionForked => "session_forked",
        }
    }

    pub(super) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|outcome| *outcome == self)
            .expect("known remount outcome")
    }
}

/// 整条推送被丢弃的原因：owner 推送泵的回推配额耗尽、响应无法编码成分块帧或 mesh tell 被拒，
/// 以及接入节点回推通道排队满、超出字节上限或组装冲突。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PushDrop {
    Budget,
    Encode,
    Tell,
    Channel,
}

impl PushDrop {
    pub(super) const ALL: [PushDrop; 4] = [
        PushDrop::Budget,
        PushDrop::Encode,
        PushDrop::Tell,
        PushDrop::Channel,
    ];

    pub(super) fn as_str(self) -> &'static str {
        match self {
            PushDrop::Budget => "budget",
            PushDrop::Encode => "encode",
            PushDrop::Tell => "tell",
            PushDrop::Channel => "channel",
        }
    }

    pub(super) fn index(self) -> usize {
        match self {
            PushDrop::Budget => 0,
            PushDrop::Encode => 1,
            PushDrop::Tell => 2,
            PushDrop::Channel => 3,
        }
    }
}

pub(super) const LOCATE_RESULTS: [&str; 4] = ["local", "foreign", "gone", "unsettled"];

/// retire 是重挂后的 page 作废广播，与 broadcast 的 all 分开计数：它在非持有
/// 节点上的未命中是常态，记为 skipped 而不是 rejected。
pub(super) const RELAY_TARGETS: [&str; 3] = ["topic", "all", "retire"];
pub(super) const RELAY_OUTCOMES: [&str; 4] = ["sent", "rejected", "delivered", "skipped"];
