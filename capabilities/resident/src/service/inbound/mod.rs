//! wire kind 26/27/28 的接收侧：`accept_call` / `accept_notify` /
//! `accept_release`，加上「按 wire kind 找到具体 `Resident` 类型」的擦除
//! vtable。三者都复用与本地 `ResidentRef` 调用同一个准入判定，不另开一条。

use super::{ResidentService, RouteError, RouteTarget};
use crate::actor::{CallReply, Envelope, PendingCall};
use crate::error::{ResidentCallError, ResidentError};
use crate::metrics::{MailboxRejectReason, NotifyDropReason, ReleaseOutcome};
use crate::placement::Locate;
use crate::table::{ResidentEnvelope, ResidentKey};
use crate::wire::{
    self, ResidentCallFrame, ResidentCallReply, ResidentReleaseFrame, ResidentReleaseOutcome,
    ResidentReleaseReply, MAX_PAYLOAD,
};
use crate::{Resident, ResidentFuture, ResidentId};
use bytes::Bytes;
use std::marker::PhantomData;
use std::sync::Arc;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::oneshot;

mod notify;
#[cfg(test)]
mod tests;

pub use notify::dispatch_notify;
pub use notify::NotifyOutcome;

/// kind -> 具体 `Resident` 类型的擦除入口；`#[resident]` 宏用
/// `crate::erased_resident::<Self>` 生成 `ResidentDecl::erased`。`pub` 只是
/// 满足「公开函数不能在签名里泄漏私有 trait」的编译期约束，非业务 API。
#[doc(hidden)]
pub trait ErasedResident: Send + Sync {
    fn call(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
        call: Bytes,
        reply_limit: u32,
    ) -> ResidentFuture<'static, Bytes>;
    fn notify(&self, service: Arc<ResidentService>, id: ResidentId, call: Bytes) -> NotifyOutcome;
    fn release(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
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
    ) -> ResidentFuture<'static, Bytes> {
        Box::pin(
            async move { encode_reply(&accept_call::<R>(&service, id, call, reply_limit).await) },
        )
    }

    fn notify(&self, service: Arc<ResidentService>, id: ResidentId, call: Bytes) -> NotifyOutcome {
        accept_notify::<R>(&service, id, call)
    }

    fn release(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
    ) -> ResidentFuture<'static, Bytes> {
        Box::pin(async move { encode_release(&accept_release::<R>(&service, id).await) })
    }
}

/// `#[resident]` 宏展开处调用的工厂函数，不是稳定 API。
#[doc(hidden)]
pub fn erased_resident<R: Resident>() -> Arc<dyn ErasedResident> {
    Arc::new(TypedResident::<R>(PhantomData))
}

/// `KIND_RESIDENT_CALL` 的 owner 侧非泛型入口；`resident_routes.rs` 只知道
/// `Arc<ResidentService>` 与 `Bytes`，kind 到具体 `R` 的分发全部在这里完
/// 成。永不失败——一切失败结局都编码进返回的 `Bytes` 本身。
#[doc(hidden)]
pub async fn dispatch_call(service: Arc<ResidentService>, payload: Bytes) -> Bytes {
    let frame: ResidentCallFrame = match wire::decode_bounded(&payload) {
        Ok(frame) => frame,
        Err(_) => return encode_reply(&ResidentCallReply::Codec),
    };
    match lookup_versioned(frame.kind, frame.version) {
        Some(entry) => {
            entry
                .erased
                .call(service, frame.id, frame.call, frame.reply_limit)
                .await
        }
        None => encode_reply(&ResidentCallReply::NotRegistered),
    }
}

/// `KIND_RESIDENT_RELEASE` 的 owner 侧入口。请求解不开时不知道对方问的是哪个实体，
/// 证明不了本机没有它的 slot，回 `Busy` 让接管方按未清除重试，而不是放行冷激活。
#[doc(hidden)]
pub async fn dispatch_release(service: Arc<ResidentService>, payload: Bytes) -> Bytes {
    let fence = service.fence().high_water();
    let Ok(frame) = wire::decode_bounded::<ResidentReleaseFrame>(&payload) else {
        let undecided = ResidentReleaseReply::new(ResidentReleaseOutcome::Busy, fence);
        return encode_release(&undecided);
    };
    match crate::declaration::lookup(frame.kind) {
        Some(entry) => entry.erased.release(service, frame.id).await,
        None => encode_release(&absent(fence)),
    }
}

/// 「本机没有这个实体」的应答仍然携带 fence 高水位：本机可能刚刚才把它停用，
/// 接管方必须拿到这个值才能发出更大的 fence。
fn absent(fence: u64) -> ResidentReleaseReply {
    ResidentReleaseReply::new(ResidentReleaseOutcome::Absent, fence)
}

pub(super) fn lookup_versioned(
    kind: u16,
    version: u32,
) -> Option<&'static crate::declaration::RegisteredResident> {
    let entry = crate::declaration::lookup(kind)?;
    (entry.decl.version == version).then_some(entry)
}

fn encode_reply(reply: &ResidentCallReply) -> Bytes {
    wire::encode_bounded(reply, MAX_PAYLOAD).unwrap_or_else(|_| {
        wire::encode_bounded(&ResidentCallReply::Codec, MAX_PAYLOAD)
            .expect("ResidentCallReply::Codec always fits MAX_PAYLOAD")
    })
}

fn encode_release(reply: &ResidentReleaseReply) -> Bytes {
    wire::encode_bounded(reply, MAX_PAYLOAD).expect("ResidentReleaseReply is a small fixed enum")
}

/// owner 侧处理一次 `KIND_RESIDENT_CALL`：与 `ResidentRef::call` 走同一个
/// `ResidentService::route`；`Foreign` / 视图不可用一律回 `NotOwner`，让调
/// 用方按自己的新视图重定向——这正是「判定」与「选目标」的唯一交汇点。
pub(crate) async fn accept_call<R: Resident>(
    service: &Arc<ResidentService>,
    id: ResidentId,
    call: Bytes,
    reply_limit: u32,
) -> ResidentCallReply {
    // 发送方的声明可能与本机不同，必须在业务解码和冷激活前执行本机上限。
    if call.len() > R::MAX_ENCODED_CALL_BYTES {
        return ResidentCallReply::TooLarge;
    }
    let call: R::Call = match wire::decode_bounded(&call) {
        Ok(call) => call,
        Err(_) => return ResidentCallReply::Codec,
    };
    let handle = match route_after_priming::<R>(service, &id).await {
        Ok(RouteTarget::Local(handle)) => handle,
        Ok(RouteTarget::Foreign(_)) => return ResidentCallReply::NotOwner,
        Err(RouteError::Resident(ResidentError::NotRegistered)) => {
            return ResidentCallReply::NotRegistered
        }
        // 容量类拒绝不是「不是 owner」：折成 `NotOwner` 会让调用方按同一份视
        // 图把重定向预算全部耗光，最终得到 `Unavailable` 而不是可区分的 `Busy`。
        Err(RouteError::Resident(ResidentError::Busy)) => return ResidentCallReply::Busy,
        Err(_) => return ResidentCallReply::NotOwner,
    };
    let (reply_tx, reply_rx) = oneshot::channel();
    let envelope: ResidentEnvelope =
        Box::new(Envelope::<R>::Call(PendingCall::new(call, reply_tx)));
    if let Err(error) = handle.inbox.try_send(envelope) {
        // 邮箱关闭说明这次激活正在停用，与本地路径的 `Unavailable` 同义：让调用方重新选路。
        return match record_mailbox_reject(service, error) {
            MailboxRejectReason::Full => ResidentCallReply::Busy,
            MailboxRejectReason::Closed => ResidentCallReply::NotOwner,
        };
    }
    match reply_rx.await {
        Err(_reply_dropped) => map_call_error::<R>(ResidentCallError::Interrupted),
        Ok(CallReply::Done(Ok(reply))) => encode_business_reply::<R>(&reply, reply_limit),
        Ok(CallReply::Done(Err(error)) | CallReply::Returned(error, _)) => {
            map_call_error::<R>(error)
        }
    }
}

/// `route()` 加一次有界的「等 primed」。`Bootstrapping` 是「本机还不知道自己是不是 owner」，与 `LeaseExpired`（已知失去归属）语义完全不同。
/// 折成同一个终局的 `NotOwner` 会让调用方在启动窗口里白白耗光重定向预算，而这段窗口每次成员变化后都必然出现一次。
/// 等待窗口取 `placement_release_timeout`：`validate()` 保证它严格小于本机 `call_timeout`，等待因此不会把调用方的 ask 拖成语义更差的 `Timeout`（owner 可能已经执行）。
async fn route_after_priming<R: Resident>(
    service: &Arc<ResidentService>,
    id: &ResidentId,
) -> Result<RouteTarget, RouteError> {
    match service.route::<R>(id) {
        Err(RouteError::Bootstrapping) => {}
        decided => return decided,
    }
    let deadline = tokio::time::Instant::now() + service.settings().placement_release_timeout;
    service.placement().wait_primed(deadline).await;
    service.route::<R>(id)
}

fn encode_business_reply<R: Resident>(reply: &R::Reply, reply_limit: u32) -> ResidentCallReply {
    let limit = (reply_limit as usize).min(R::MAX_ENCODED_REPLY_BYTES);
    match wire::encode_bounded(reply, limit) {
        Ok(bytes) => ResidentCallReply::Ok(bytes),
        Err(_) => ResidentCallReply::TooLarge,
    }
}

fn map_call_error<R: Resident>(error: ResidentCallError<R::Error>) -> ResidentCallReply {
    match error {
        ResidentCallError::Business(business) => encode_error_bytes::<R>(&business)
            .map(ResidentCallReply::Business)
            .unwrap_or(ResidentCallReply::Codec),
        ResidentCallError::Activate(business) => encode_error_bytes::<R>(&business)
            .map(ResidentCallReply::ActivateFailed)
            .unwrap_or(ResidentCallReply::Codec),
        ResidentCallError::Busy => ResidentCallReply::Busy,
        ResidentCallError::Superseded => ResidentCallReply::Superseded,
        ResidentCallError::TooLarge => ResidentCallReply::TooLarge,
        ResidentCallError::Codec => ResidentCallReply::Codec,
        ResidentCallError::Panic => ResidentCallReply::Panic,
        // 超时有专属变体：`Busy` 的合同是「没执行过，可安全重试」，而超时的
        // handler 可能已经把副作用做了一半，两者不能合并。
        ResidentCallError::Timeout => ResidentCallReply::Timeout,
        // actor 在 handler 执行中被 abort：可能已执行，不能折成可重试的 `Busy`。
        // wire 上与超时共用「可能已执行、不重试」的 `Timeout`。
        ResidentCallError::Interrupted => ResidentCallReply::Timeout,
        ResidentCallError::Unavailable | ResidentCallError::Closed => ResidentCallReply::NotOwner,
        ResidentCallError::NotRegistered => ResidentCallReply::NotRegistered,
    }
}

fn encode_error_bytes<R: Resident>(error: &R::Error) -> Option<Bytes> {
    wire::encode_bounded(error, R::MAX_ENCODED_REPLY_BYTES).ok()
}

/// owner 侧处理一次 `KIND_RESIDENT_NOTIFY`：全程没有 `.await`，与 fabric
/// `register_tell` 的同步处理器签名天然匹配。本机不是 owner 时只报告当前视图
/// 认为的 owner，转发与否由 [`notify::dispatch_notify`] 按 `hops` 决定。
pub(crate) fn accept_notify<R: Resident>(
    service: &Arc<ResidentService>,
    id: ResidentId,
    call: Bytes,
) -> NotifyOutcome {
    if call.len() > R::MAX_ENCODED_CALL_BYTES {
        return NotifyOutcome::Dropped(NotifyDropReason::Codec);
    }
    let Ok(call) = wire::decode_bounded::<R::Call>(&call) else {
        return NotifyOutcome::Dropped(NotifyDropReason::Codec);
    };
    let handle = match service.route::<R>(&id) {
        Ok(RouteTarget::Local(handle)) => handle,
        Ok(RouteTarget::Foreign(node)) => return NotifyOutcome::Forward(node),
        // 放置面还没算过第一次：这是启动窗口，不是「没有可用 owner」。判定交
        // 给 `dispatch_notify` 在等满 `primed` 之后重做一次。
        Err(RouteError::Bootstrapping) => return NotifyOutcome::Bootstrapping,
        Err(_) => return NotifyOutcome::Dropped(NotifyDropReason::Unavailable),
    };
    let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Notify { call });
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

/// owner 侧处理一次 `KIND_RESIDENT_RELEASE`（设计 §5.3）：
/// `Absent`（本机没有该 slot）/ `Retained`（我的视图仍判定我是 owner，拒绝
/// 释放）/ `Released`（在 `release_timeout` 内完成停用）/ `Busy`（未完成）。
pub(crate) async fn accept_release<R: Resident>(
    service: &Arc<ResidentService>,
    id: ResidentId,
) -> ResidentReleaseReply {
    let key = ResidentKey {
        kind: R::KIND,
        id: id.clone(),
    };
    let digest = id.digest::<R>();
    let table = service.table();
    let now = tokio::time::Instant::now();
    let handle = match table.get(&key, &digest) {
        Some(handle) => handle,
        None => {
            // 没有 slot 不等于「不是 owner」：本机可能只是还没冷激活。只认 Local 一种：degraded 或租约失效的进程无法冷激活。
            if matches!(
                service.placement().locate_new(&digest, now),
                Locate::Local(_)
            ) {
                service.metrics().record_release(ReleaseOutcome::Retained);
                return reply_with_fence(service, ResidentReleaseOutcome::Retained);
            }
            // 两次查表之间本机可能按旧视图插入了 slot；判定之后的插入必须在分片写锁内通过对这份或更新视图的复核。
            let Some(handle) = table.get(&key, &digest) else {
                service.metrics().record_release(ReleaseOutcome::Absent);
                return absent(service.fence().high_water());
            };
            handle
        }
    };
    if matches!(
        service
            .placement()
            .locate_existing(&digest, &handle.verified_epoch, now),
        Locate::Local(_)
    ) {
        service.metrics().record_release(ReleaseOutcome::Retained);
        return reply_with_fence(service, ResidentReleaseOutcome::Retained);
    }
    handle.yield_ownership();
    let release_timeout = service.settings().placement_release_timeout;
    match tokio::time::timeout(release_timeout, table.wait_absent(&key, &digest)).await {
        Ok(()) => {
            service.metrics().record_release(ReleaseOutcome::Released);
            reply_with_fence(service, ResidentReleaseOutcome::Released)
        }
        Err(_elapsed) => {
            service.metrics().record_release(ReleaseOutcome::Busy);
            reply_with_fence(service, ResidentReleaseOutcome::Busy)
        }
    }
}

/// fence 高水位在停用完成之后才读：这样它必然覆盖本机对该实体发放过的最后
/// 一个 fence，接管方 `max + 1` 之后的写入一定赢过前任的任何迟到写入。
fn reply_with_fence(
    service: &Arc<ResidentService>,
    outcome: ResidentReleaseOutcome,
) -> ResidentReleaseReply {
    ResidentReleaseReply::new(outcome, service.fence().high_water())
}
