//! `KIND_RESIDENT_NOTIFY` 入站接收侧：实现至多一次投递语义；视图切换窗口内接收方若非当前归属节点则最多转发一跳，其余异常计入 `kxed_resident_notify_drop_total`。

use super::ResidentService;
use crate::fabric::{Dest, NodeId, Reject, KIND_RESIDENT_NOTIFY};
use crate::resident::metrics::NotifyDropReason;
use crate::resident::registration::lookup;
use crate::resident::registration::RegisteredResident;
use crate::resident::wire::{self, ResidentCallFrame, MAX_PAYLOAD};
use bytes::Bytes;
use std::future::Future;
use std::sync::Arc;
use tokio::sync::OwnedSemaphorePermit;

#[cfg(test)]
mod tests;

/// [`super::accept_notify`] 的同步判定结果，供入站通知分发层决定入队、转发、等待就绪或丢弃。
#[doc(hidden)]
pub enum NotifyOutcome {
    Queued,
    Forward(NodeId),
    Bootstrapping,
    Dropped(NotifyDropReason),
}

/// `tell` 同步分发入口：将单跳转发与放置就绪等待交由有界后台任务执行，结果计入通知指标。
#[doc(hidden)]
pub fn dispatch_notify(service: Arc<ResidentService>, payload: Bytes) -> Result<(), Reject> {
    let frame: ResidentCallFrame = match wire::decode_bounded(&payload) {
        Ok(frame) => frame,
        Err(_) => return drop(&service, NotifyDropReason::Codec),
    };
    let Some(entry) = lookup(frame.kind) else {
        return drop(&service, NotifyDropReason::Unregistered);
    };
    let hops = frame.hops;
    let forwarded = ResidentCallFrame {
        hops: hops.saturating_add(1),
        ..frame.clone()
    };
    let outcome = entry
        .erased
        .notify(service.clone(), frame.id.clone(), frame.call.clone());
    if matches!(outcome, NotifyOutcome::Bootstrapping) {
        // 传输层已回传接收确认，启动窗口内在独立有界任务中等候 `primed` 后重做归属判定。
        return spawn_after_priming(&service, entry, frame, forwarded, hops);
    }
    settle(&service, outcome, hops, forwarded)
}

fn settle(
    service: &Arc<ResidentService>,
    outcome: NotifyOutcome,
    hops: u8,
    forwarded: ResidentCallFrame,
) -> Result<(), Reject> {
    match outcome {
        NotifyOutcome::Queued => Ok(()),
        NotifyOutcome::Dropped(reason) => drop(service, reason),
        // 等待窗口耗尽仍未完成首次就绪，单独计入 `Bootstrapping` 以区分常规无可用归属节点。
        NotifyOutcome::Bootstrapping => drop(service, NotifyDropReason::Bootstrapping),
        // 已转发一跳后目标仍非归属节点，直接丢弃以防视图未收敛节点间往返循环。
        NotifyOutcome::Forward(_) if hops >= 1 => drop(service, NotifyDropReason::Relocated),
        NotifyOutcome::Forward(owner) => forward(service, owner, forwarded),
    }
}

/// 放置视图尚未完成首次就绪时派生后台等待任务，在 `call_timeout` 内等待 `primed` 后重新执行通知投递判定。
fn spawn_after_priming(
    service: &Arc<ResidentService>,
    entry: &'static RegisteredResident,
    frame: ResidentCallFrame,
    forwarded: ResidentCallFrame,
    hops: u8,
) -> Result<(), Reject> {
    let deadline = tokio::time::Instant::now() + service.settings().call_timeout;
    let mut closed = service.closed_signal();
    let placement = service.placement();
    let owned = service.clone();
    let spawned = spawn_bounded(service, move |permit| async move {
        let _permit = permit;
        let primed = tokio::select! {
            _ = closed.wait_for(|closed| *closed) => false,
            primed = placement.wait_primed(deadline) => primed,
        };
        if !primed {
            owned
                .metrics()
                .record_notify_drop(NotifyDropReason::Bootstrapping);
            return;
        }
        let outcome = entry.erased.notify(owned.clone(), frame.id, frame.call);
        let _ = settle(&owned, outcome, hops, forwarded);
    });
    if spawned {
        Ok(())
    } else {
        drop(service, NotifyDropReason::Capacity)
    }
}

fn forward(
    service: &Arc<ResidentService>,
    owner: NodeId,
    forwarded: ResidentCallFrame,
) -> Result<(), Reject> {
    let Some(fabric) = service.fabric().cloned() else {
        return drop(service, NotifyDropReason::Unavailable);
    };
    let Ok(payload) = wire::encode_bounded(&forwarded, MAX_PAYLOAD) else {
        return drop(service, NotifyDropReason::Codec);
    };
    let deadline = service.settings().call_timeout;
    let mut closed = service.closed_signal();
    let owned = service.clone();
    let spawned = spawn_bounded(service, move |permit| async move {
        // 监听服务关闭信号以便在 `drain` 后立即终止转发，避免停机后访问 Fabric。
        let _permit = permit;
        let forward = fabric.tell_acked(Dest::Node(owner), KIND_RESIDENT_NOTIFY, payload, deadline);
        let outcome = tokio::select! {
            _ = closed.wait_for(|closed| *closed) => Err(()),
            result = forward => result.map_err(|_| ()),
        };
        match outcome {
            Ok(()) => owned.metrics().record_notify_forward(),
            Err(()) => owned
                .metrics()
                .record_notify_drop(NotifyDropReason::ForwardFailed),
        }
    });
    if spawned {
        Ok(())
    } else {
        drop(service, NotifyDropReason::Capacity)
    }
}

/// 在有界信号量预算内派生后台通知任务；许可耗尽时立即返回 `false` 丢弃当前通知，不形成无界隐性排队。
fn spawn_bounded<F>(
    service: &Arc<ResidentService>,
    task: impl FnOnce(OwnedSemaphorePermit) -> F,
) -> bool
where
    F: Future<Output = ()> + Send + 'static,
{
    let Ok(permit) = service.notify_task_budget().clone().try_acquire_owned() else {
        return false;
    };
    service.table().tracker().spawn(task(permit));
    true
}

fn drop(service: &ResidentService, reason: NotifyDropReason) -> Result<(), Reject> {
    service.metrics().record_notify_drop(reason);
    Err(match reason {
        // 传输层已在处理器前发送确认，`Reject` 仅写入接收侧告警日志与入站丢弃计数。
        NotifyDropReason::Mailbox | NotifyDropReason::Capacity => Reject::Busy,
        _ => Reject::NoRoute,
    })
}
