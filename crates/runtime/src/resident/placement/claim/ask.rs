//! 向单个前任发送 `KIND_RESIDENT_RELEASE` 并把应答或传输失败归为握手结论。

use super::super::ClaimOutcome;
use crate::fabric::{AskError, Dest, FabricHandle, NodeId, KIND_RESIDENT_RELEASE};
use crate::resident::fence::FenceSource;
use crate::resident::table::ResidentKey;
use crate::resident::wire::{
    self, ResidentReleaseFrame, ResidentReleaseOutcome, ResidentReleaseReply,
};
use std::time::Duration;

pub(super) enum ReleaseAskOutcome {
    Cleared(ClaimOutcome),
    Retry,
    /// 对端过载（`AskError::is_backpressure`）：退避后重试同一个前任。
    Backpressure,
    /// 请求确定没到对端 handler（`is_never_delivered`）：重发安全。
    Unreachable,
    /// 对端 handler 可能已经执行（`may_have_executed`）：不重试，判未清除。
    Uncertain,
}

pub(super) async fn ask_release(
    fabric: &FabricHandle,
    fence: &FenceSource,
    predecessor: NodeId,
    key: &ResidentKey,
    deadline: Duration,
) -> ReleaseAskOutcome {
    let frame = ResidentReleaseFrame {
        kind: key.kind,
        id: key.id.clone(),
    };
    let Ok(payload) = wire::encode_bounded(&frame, wire::MAX_PAYLOAD) else {
        return ReleaseAskOutcome::Unreachable;
    };
    match fabric
        .ask(
            Dest::Node(predecessor),
            KIND_RESIDENT_RELEASE,
            payload,
            deadline,
        )
        .await
    {
        Ok(bytes) => match wire::decode_bounded::<ResidentReleaseReply>(&bytes) {
            Ok(reply) => {
                // 吸收前任回报的 fence 高水位以保证后续本地 fence 严格递增；超出前导上限时按未清除处理。
                if !fence.observe(reply.fence) {
                    return ReleaseAskOutcome::Uncertain;
                }
                match reply.outcome {
                    ResidentReleaseOutcome::Released => {
                        ReleaseAskOutcome::Cleared(ClaimOutcome::Released)
                    }
                    ResidentReleaseOutcome::Absent => {
                        ReleaseAskOutcome::Cleared(ClaimOutcome::Absent)
                    }
                    ResidentReleaseOutcome::Retained | ResidentReleaseOutcome::Busy => {
                        ReleaseAskOutcome::Retry
                    }
                }
            }
            Err(_) => ReleaseAskOutcome::Unreachable,
        },
        Err(error) => ask_failure(&error),
    }
}

/// 复用 `AskError` 的失败分类方法映射握手结论，确保背压、未送达与结局未知三类路径完备覆盖。
pub(super) fn ask_failure(error: &AskError) -> ReleaseAskOutcome {
    if error.is_backpressure() {
        return ReleaseAskOutcome::Backpressure;
    }
    if error.is_never_delivered() {
        return ReleaseAskOutcome::Unreachable;
    }
    ReleaseAskOutcome::Uncertain
}
