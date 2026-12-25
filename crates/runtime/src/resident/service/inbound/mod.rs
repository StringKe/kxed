//! 跨节点消息接收侧：处理 `KIND_RESIDENT_CALL`、`KIND_RESIDENT_NOTIFY` 与 `KIND_RESIDENT_RELEASE`，通过类型擦除虚表复用本地 `route()` 准入逻辑。

use super::{ResidentService, RouteError, RouteTarget};
use crate::fabric::NodeId;
use crate::resident::actor::{CallReply, Envelope, PendingCall};
use crate::resident::error::{ResidentCallError, ResidentError};
use crate::resident::metrics::{MailboxRejectReason, NotifyDropReason};
use crate::resident::table::ResidentEnvelope;
use crate::resident::wire::{
    self, MAX_PAYLOAD, ResidentCallFrame, ResidentCallReply, ResidentReleaseFrame,
    ResidentReleaseOutcome, ResidentReleaseReply,
};
use crate::resident::{Resident, ResidentFuture, ResidentId};
use bytes::Bytes;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::oneshot;

mod notify;
mod release;
mod reply;
#[cfg(test)]
mod tests;

use release::{absent, accept_release};
use reply::{encode_business_reply, map_call_error};

pub use notify::NotifyOutcome;
pub use notify::dispatch_notify;

/// 按 `kind` 分派到具体 `Resident` 类型的擦除特征，由 `#[resident]` 通过 [`erased_resident`] 构造注册项。
#[doc(hidden)]
pub trait ErasedResident: Send + Sync {
    fn call(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
        call: Bytes,
        reply_limit: u32,
        budget: Duration,
    ) -> ResidentFuture<'static, Bytes>;
    fn notify(&self, service: Arc<ResidentService>, id: ResidentId, call: Bytes) -> NotifyOutcome;
    fn release(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
        source: Option<NodeId>,
    ) -> ResidentFuture<'static, Bytes>;
}

struct TypedResident<R>(PhantomData<fn() -> R>);

impl<R: Resident> ErasedResident for TypedResident<R> {
    fn call(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
        call: Bytes,
        reply_limit: u32,
        budget: Duration,
    ) -> ResidentFuture<'static, Bytes> {
        Box::pin(async move {
            encode_reply(&accept_call::<R>(&service, id, call, reply_limit, budget).await)
        })
    }

    fn notify(&self, service: Arc<ResidentService>, id: ResidentId, call: Bytes) -> NotifyOutcome {
        accept_notify::<R>(&service, id, call)
    }

    fn release(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
        source: Option<NodeId>,
    ) -> ResidentFuture<'static, Bytes> {
        Box::pin(async move { encode_release(&accept_release::<R>(&service, id, source).await) })
    }
}

/// `#[resident]` 宏展开处调用的工厂函数，不是稳定 API。
#[doc(hidden)]
pub fn erased_resident<R: Resident>() -> Arc<dyn ErasedResident> {
    Arc::new(TypedResident::<R>(PhantomData))
}

/// `KIND_RESIDENT_CALL` 的非泛型分发入口，将全部失败结局统一编码进返回的 `Bytes`。
#[doc(hidden)]
pub async fn dispatch_call(service: Arc<ResidentService>, payload: Bytes) -> Bytes {
    let frame: ResidentCallFrame = match wire::decode_bounded(&payload) {
        Ok(frame) => frame,
        Err(_) => return encode_reply(&ResidentCallReply::Codec),
    };
    match crate::resident::registration::lookup(frame.kind) {
        Some(entry) => {
            let budget = Duration::from_millis(frame.budget_ms);
            entry
                .erased
                .call(service, frame.id, frame.call, frame.reply_limit, budget)
                .await
        }
        None => encode_reply(&ResidentCallReply::NotRegistered),
    }
}

/// `KIND_RESIDENT_RELEASE` 入站分发入口，`source` 为 Fabric 会话认证的请求节点；请求解码失败时返回 `Busy` 令接管方按未清除重试。
#[doc(hidden)]
pub async fn dispatch_release(
    service: Arc<ResidentService>,
    source: Option<NodeId>,
    payload: Bytes,
) -> Bytes {
    let fence = service.fence().high_water();
    let Ok(frame) = wire::decode_bounded::<ResidentReleaseFrame>(&payload) else {
        let undecided = ResidentReleaseReply::new(ResidentReleaseOutcome::Busy, fence);
        return encode_release(&undecided);
    };
    match crate::resident::registration::lookup(frame.kind) {
        Some(entry) => entry.erased.release(service, frame.id, source).await,
        None => encode_release(&absent(fence)),
    }
}

/// 只有携带 handler 结果的 `Ok`/`Business` 可能放不下，回退值因此必须表达「已执行」。
fn encode_reply(reply: &ResidentCallReply) -> Bytes {
    wire::encode_bounded(reply, MAX_PAYLOAD).unwrap_or_else(|_| {
        wire::encode_bounded(&ResidentCallReply::ReplyUndeliverable, MAX_PAYLOAD)
            .expect("ResidentCallReply::ReplyUndeliverable always fits MAX_PAYLOAD")
    })
}

fn encode_release(reply: &ResidentReleaseReply) -> Bytes {
    wire::encode_bounded(reply, MAX_PAYLOAD).expect("ResidentReleaseReply is a small fixed enum")
}

/// 处理单次入站 `KIND_RESIDENT_CALL`：复用 `ResidentService::route`，非本机归属或视图不可用时返回 `NotOwner` 供调用方重定向或退避。
pub(crate) async fn accept_call<R: Resident>(
    service: &Arc<ResidentService>,
    id: ResidentId,
    call: Bytes,
    reply_limit: u32,
    budget: Duration,
) -> ResidentCallReply {
    let deadline = inbound_deadline(service, budget);
    // 发送方的声明可能与本机不同，必须在业务解码和冷激活前执行本机上限。
    let encoded_len = call.len();
    if encoded_len > R::MAX_ENCODED_CALL_BYTES {
        return ResidentCallReply::TooLarge;
    }
    let call: R::Call = match wire::decode_bounded(&call) {
        Ok(call) => call,
        Err(_) => return ResidentCallReply::Codec,
    };
    // 本机没有这种消息（滚动升级期对端更新）时在冷激活之前拒绝，调用方得到可重发的 503。
    if !R::accepts(&call) {
        return ResidentCallReply::NotRegistered;
    }
    // 与本地路径的过期守卫同一条判定：没人等应答时选路只会冷激活一个用不上的实例。
    if tokio::time::Instant::now() >= deadline {
        return ResidentCallReply::Timeout;
    }
    let (handle, queued_bytes) =
        match route_after_priming::<R>(service, &id, encoded_len, deadline).await {
            Ok(RouteTarget::Local(handle, budget)) => (handle, budget),
            Ok(RouteTarget::Foreign(_)) => return ResidentCallReply::NotOwner,
            Err(RouteError::Resident(ResidentError::NotRegistered)) => {
                return ResidentCallReply::NotRegistered;
            }
            // 容量与邮箱字节耗尽属于过载而非非归属，返回 `Busy` 供调用方退避重试。
            Err(RouteError::Resident(ResidentError::Busy) | RouteError::MailboxBytes) => {
                return ResidentCallReply::Busy;
            }
            Err(_) => return ResidentCallReply::NotOwner,
        };
    if tokio::time::Instant::now() >= deadline {
        return ResidentCallReply::Timeout;
    }
    let Ok(_in_flight) = handle.remote_calls.clone().try_acquire_owned() else {
        service
            .metrics()
            .record_mailbox_reject(MailboxRejectReason::RemoteCalls);
        return ResidentCallReply::Busy;
    };
    let (reply_tx, reply_rx) = oneshot::channel();
    let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Call(
        PendingCall::new(call, reply_tx).with_budget(queued_bytes),
    ));
    if let Err(error) = handle.inbox.try_send(envelope) {
        // 邮箱关闭说明这次激活正在停用，与本地路径的 `Unavailable` 同义：让调用方重新选路。
        return match record_mailbox_reject(service, error) {
            MailboxRejectReason::Closed => ResidentCallReply::NotOwner,
            MailboxRejectReason::Full
            | MailboxRejectReason::Bytes
            | MailboxRejectReason::RemoteCalls => ResidentCallReply::Busy,
        };
    }
    // 到期即丢弃接收端：actor 出队时据此跳过这次调用，不为已放弃的调用方执行 handler。
    let Ok(replied) = tokio::time::timeout_at(deadline, reply_rx).await else {
        return ResidentCallReply::Timeout;
    };
    match replied {
        Err(_reply_dropped) => map_call_error::<R>(ResidentCallError::Interrupted),
        Ok(CallReply::Done(Ok(reply))) => encode_business_reply::<R>(&reply, reply_limit),
        Ok(CallReply::Done(Err(error)) | CallReply::Returned(error, _)) => {
            map_call_error::<R>(error)
        }
    }
}

/// 取调用方剩余预算与本机 `activate_timeout + call_timeout` 的较小值作为入站等待截止时刻。
fn inbound_deadline(service: &ResidentService, budget: Duration) -> tokio::time::Instant {
    let settings = service.settings();
    let local = settings
        .activate_timeout
        .saturating_add(settings.call_timeout);
    tokio::time::Instant::now() + budget.min(local)
}

/// `route()` 加一次有界的「等 primed」。`Bootstrapping` 是「本机还不知道自己是不是 owner」，与 `LeaseExpired`（已知失去归属）语义完全不同。
/// 折成同一个终局的 `NotOwner` 会让调用方在启动窗口里白白耗光重定向预算，而这段窗口每次成员变化后都必然出现一次。
/// 等待窗口取 `placement_release_timeout`：`validate()` 保证它严格小于本机 `call_timeout`，等待因此不会把调用方的 ask 拖成语义更差的 `Timeout`（owner 可能已经执行）。
async fn route_after_priming<R: Resident>(
    service: &Arc<ResidentService>,
    id: &ResidentId,
    encoded_len: usize,
    call_deadline: tokio::time::Instant,
) -> Result<RouteTarget, RouteError> {
    match service.route::<R>(id, encoded_len) {
        Err(RouteError::Bootstrapping) => {}
        decided => return decided,
    }
    let window = tokio::time::Instant::now() + service.settings().placement_release_timeout;
    service
        .placement()
        .wait_primed(window.min(call_deadline))
        .await;
    service.route::<R>(id, encoded_len)
}

/// 同步处理单次入站 `KIND_RESIDENT_NOTIFY`；非本机归属时返回目标节点，由 [`notify::dispatch_notify`] 依据 `hops` 决定转发一跳或丢弃。
pub(crate) fn accept_notify<R: Resident>(
    service: &Arc<ResidentService>,
    id: ResidentId,
    call: Bytes,
) -> NotifyOutcome {
    let encoded_len = call.len();
    if encoded_len > R::MAX_ENCODED_CALL_BYTES {
        return NotifyOutcome::Dropped(NotifyDropReason::Codec);
    }
    let Ok(call) = wire::decode_bounded::<R::Call>(&call) else {
        return NotifyOutcome::Dropped(NotifyDropReason::Codec);
    };
    if !R::accepts(&call) {
        return NotifyOutcome::Dropped(NotifyDropReason::Codec);
    }
    let (handle, budget) = match service.route::<R>(&id, encoded_len) {
        Ok(RouteTarget::Local(handle, budget)) => (handle, budget),
        Ok(RouteTarget::Foreign(node)) => return NotifyOutcome::Forward(node),
        Err(RouteError::MailboxBytes) => return NotifyOutcome::Dropped(NotifyDropReason::Mailbox),
        // 放置视图尚未完成首次就绪，交由 `dispatch_notify` 等待 `primed` 后重试判定。
        Err(RouteError::Bootstrapping) => return NotifyOutcome::Bootstrapping,
        // 实例、ID 字节或握手占位达到上限属于本机容量饱和，单独计入 `Capacity` 丢弃原因。
        Err(RouteError::Resident(ResidentError::Busy)) => {
            return NotifyOutcome::Dropped(NotifyDropReason::Capacity);
        }
        Err(_) => return NotifyOutcome::Dropped(NotifyDropReason::Unavailable),
    };
    let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Notify {
        call,
        _budget: Some(budget),
        span: tracing::Span::current(),
    });
    match handle.inbox.try_send(envelope) {
        Ok(()) => NotifyOutcome::Queued,
        Err(error) => {
            record_mailbox_reject(service, error);
            NotifyOutcome::Dropped(NotifyDropReason::Mailbox)
        }
    }
}

fn record_mailbox_reject<T>(
    service: &ResidentService,
    error: TrySendError<T>,
) -> MailboxRejectReason {
    let reason = match error {
        TrySendError::Full(_) => MailboxRejectReason::Full,
        TrySendError::Closed(_) => MailboxRejectReason::Closed,
    };
    service.metrics().record_mailbox_reject(reason);
    reason
}
