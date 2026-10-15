//! 向单个前任发送 `KIND_RESIDENT_RELEASE` 并把应答或传输失败归为握手结论。

use super::super::ClaimOutcome;
use crate::fence::FenceSource;
use crate::table::ResidentKey;
use crate::wire::{self, ResidentReleaseFrame, ResidentReleaseOutcome, ResidentReleaseReply};
use kxed_fabric::{AskError, Dest, FabricHandle, NodeId, KIND_RESIDENT_RELEASE};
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
                // 无论结局如何都吸收前任的 fence 高水位：本机后续发放的 fence
                // 必须大于它；越界的高水位吸收不了，本机 fence 就无法保证大于前任。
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
            // 应答解不开与联系不上同样证明不了对方已放弃所有权，按 Unreachable
            // 处理：前任仍在视图里就重试，已离开或被排除则等满 lease_wait_until。
            Err(_) => ReleaseAskOutcome::Unreachable,
        },
        Err(error) => ask_failure(&error),
    }
}

/// 传输层失败到握手结论的映射。三条判据来自 Fabric 自己（`AskError` 的分类是穷
/// 尽 match），这里不再抄一份变体表：抄一份就会在新增变体时静默漏判，把可能已
/// 执行的释放当成「没送到」重发。
pub(super) fn ask_failure(error: &AskError) -> ReleaseAskOutcome {
    if error.is_backpressure() {
        return ReleaseAskOutcome::Backpressure;
    }
    if error.is_never_delivered() {
        return ReleaseAskOutcome::Unreachable;
    }
    ReleaseAskOutcome::Uncertain
}
