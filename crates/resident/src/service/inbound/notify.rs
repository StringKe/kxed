//! `KIND_RESIDENT_NOTIFY` 的接收侧：notify 是 at-most-once。发送方在 ack 到达
//! 时只知道「owner 进程的传输层收下了」，视图切换窗口内接收方可能已不是
//! owner：这里转发恰好一跳，其余情况计入 `kxed_resident_notify_dropped_total`。

use super::{lookup_versioned, ResidentService};
use crate::metrics::NotifyDropReason;
use crate::wire::{self, ResidentCallFrame, MAX_PAYLOAD};
use bytes::Bytes;
use kxed_fabric::{Dest, NodeId, Reject, KIND_RESIDENT_NOTIFY};
use std::sync::Arc;

/// [`super::accept_notify`] 的结果：投递成功、当前视图认为 owner 是别人，或
/// 已经确定丢弃。`pub` 只为满足 `ErasedResident` 的可见性约束，非业务 API。
#[doc(hidden)]
pub enum NotifyOutcome {
    Queued,
    Forward(NodeId),
    Dropped(NotifyDropReason),
}

/// `tell` 处理器要求同步返回；转发本身放进独立任务，成功与否只体现在指标里。
#[doc(hidden)]
pub fn dispatch_notify(service: Arc<ResidentService>, payload: Bytes) -> Result<(), Reject> {
    let frame: ResidentCallFrame = match wire::decode_bounded(&payload) {
        Ok(frame) => frame,
        Err(_) => return drop(&service, NotifyDropReason::Codec),
    };
    let Some(entry) = lookup_versioned(frame.kind, frame.version) else {
        return drop(&service, NotifyDropReason::Unregistered);
    };
    let hops = frame.hops;
    let forwarded = ResidentCallFrame {
        hops: hops.saturating_add(1),
        ..frame.clone()
    };
    match entry.erased.notify(service.clone(), frame.id, frame.call) {
        NotifyOutcome::Queued => Ok(()),
        NotifyOutcome::Dropped(reason) => drop(&service, reason),
        // 第二跳仍然不是 owner：两个进程的视图互相不一致，继续转发只会在它们
        // 之间来回弹跳，直到视图收敛前这条 notify 只能丢。
        NotifyOutcome::Forward(_) if hops >= 1 => drop(&service, NotifyDropReason::Relocated),
        NotifyOutcome::Forward(owner) => {
            let Some(fabric) = service.fabric().cloned() else {
                return drop(&service, NotifyDropReason::Unavailable);
            };
            let Ok(payload) = wire::encode_bounded(&forwarded, MAX_PAYLOAD) else {
                return drop(&service, NotifyDropReason::Codec);
            };
            let deadline = service.settings().call_timeout;
            tokio::spawn(async move {
                match fabric
                    .tell_acked(Dest::Node(owner), KIND_RESIDENT_NOTIFY, payload, deadline)
                    .await
                {
                    Ok(()) => service.metrics().record_notify_forwarded(),
                    Err(_) => service
                        .metrics()
                        .record_notify_dropped(NotifyDropReason::ForwardFailed),
                }
            });
            Ok(())
        }
    }
}

fn drop(service: &ResidentService, reason: NotifyDropReason) -> Result<(), Reject> {
    service.metrics().record_notify_dropped(reason);
    Err(match reason {
        NotifyDropReason::Mailbox => Reject::Busy,
        _ => Reject::NoRoute,
    })
}
