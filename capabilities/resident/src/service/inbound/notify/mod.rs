//! `KIND_RESIDENT_NOTIFY` 的接收侧：notify 是 at-most-once。发送方在 ack 到达
//! 时只知道「owner 进程的传输层收下了」，视图切换窗口内接收方可能已不是
//! owner：这里转发恰好一跳，其余情况计入 `kxed_resident_notify_dropped_total`。

use super::{lookup_versioned, ResidentService};
use crate::declaration::RegisteredResident;
use crate::metrics::NotifyDropReason;
use crate::wire::{self, ResidentCallFrame, MAX_PAYLOAD};
use bytes::Bytes;
use kxed_fabric::{Dest, NodeId, Reject, KIND_RESIDENT_NOTIFY};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::OwnedSemaphorePermit;

#[cfg(test)]
mod tests;

/// [`super::accept_notify`] 的结果：投递成功、当前视图认为 owner 是别人、放置
/// 面还没算过第一次，或已经确定丢弃。`pub` 只为满足 `ErasedResident` 的可见性
/// 约束，非业务 API。
#[doc(hidden)]
pub enum NotifyOutcome {
    Queued,
    Forward(NodeId),
    Bootstrapping,
    Dropped(NotifyDropReason),
}

/// `tell` 处理器要求同步返回；转发与「等放置面就绪」都放进独立任务，成功与否
/// 只体现在指标里。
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
    let outcome = entry
        .erased
        .notify(service.clone(), frame.id.clone(), frame.call.clone());
    if matches!(outcome, NotifyOutcome::Bootstrapping) {
        // 「还不知道自己是不是 owner」不是终局失败：ack 已经发出，等一个有界
        // 窗口再判定一次远比立刻丢弃正确，等待只能放进独立任务。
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
        // 等满窗口仍然判不出归属：集群还没准备好，与「没有可用 owner」分开
        // 计数，否则运维分不清这两种完全不同的处境。
        NotifyOutcome::Bootstrapping => drop(service, NotifyDropReason::Bootstrapping),
        // 第二跳仍然不是 owner：两个进程的视图互相不一致，继续转发只会在它们
        // 之间来回弹跳，直到视图收敛前这条 notify 只能丢。
        NotifyOutcome::Forward(_) if hops >= 1 => drop(service, NotifyDropReason::Relocated),
        NotifyOutcome::Forward(owner) => forward(service, owner, forwarded),
    }
}

/// 放置面还没算过第一次时的重判：在 `call_timeout` 内等 `primed`，然后原样重
/// 走一次判定。这条路径不再占用调用方的连接，等待窗口因此可以取整个调用超时。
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
                .record_notify_dropped(NotifyDropReason::Bootstrapping);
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
        // 转发任务不在 managed task 组里，drain 之后必须自己停下，否则它还能
        // 在 shutdown 之后触达 Fabric 与已经清空的 AppState。
        let _permit = permit;
        let forward = fabric.tell_acked(Dest::Node(owner), KIND_RESIDENT_NOTIFY, payload, deadline);
        let outcome = tokio::select! {
            _ = closed.wait_for(|closed| *closed) => Err(()),
            result = forward => result.map_err(|_| ()),
        };
        match outcome {
            Ok(()) => owned.metrics().record_notify_forwarded(),
            Err(()) => owned
                .metrics()
                .record_notify_dropped(NotifyDropReason::ForwardFailed),
        }
    });
    if spawned {
        Ok(())
    } else {
        drop(service, NotifyDropReason::Capacity)
    }
}

/// notify 派生任务的唯一 spawn 点：`dispatch_notify` spawn 之后立刻归还传输层
/// credit，任务数因此只受入站速率约束。许可随任务持有到结束，拿不到就丢弃这一
/// 条——排队等许可会把「至多一次投递」变成一个无界的隐性队列。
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
    service.metrics().record_notify_dropped(reason);
    Err(match reason {
        // Fabric 在 handler 之前已回 ack，Reject 不回到发送方，只进接收侧 warn
        // 日志与 inbound drop 计数；这里区分容量与路由只为日志可读。
        NotifyDropReason::Mailbox | NotifyDropReason::Capacity => Reject::Busy,
        _ => Reject::NoRoute,
    })
}
