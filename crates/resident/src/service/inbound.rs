//! wire kind 26/27/28 的接收侧：`accept_call` / `accept_notify` /
//! `accept_release`，加上「按 wire kind 找到具体 `Resident` 类型」的擦除
//! vtable。三者都复用与本地 `ResidentRef` 调用同一个准入判定，不另开一条。

use super::{ResidentService, RouteError, RouteTarget};
use crate::actor::Envelope;
use crate::error::{ResidentCallError, ResidentError};
use crate::metrics::{MailboxRejectReason, ReleaseOutcome};
use crate::placement::Locate;
use crate::table::{ResidentEnvelope, ResidentKey, ResidentTable};
use crate::wire::{
    self, ResidentCallFrame, ResidentCallReply, ResidentReleaseFrame, ResidentReleaseReply,
    MAX_PAYLOAD,
};
use crate::{Resident, ResidentFuture, ResidentId};
use bytes::Bytes;
use kxed_fabric::Reject;
use std::marker::PhantomData;
use std::sync::Arc;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::oneshot;

#[cfg(test)]
mod tests;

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
    fn notify(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
        call: Bytes,
    ) -> Result<(), Reject>;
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

    fn notify(
        &self,
        service: Arc<ResidentService>,
        id: ResidentId,
        call: Bytes,
    ) -> Result<(), Reject> {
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

/// `KIND_RESIDENT_NOTIFY` 的 owner 侧入口；`tell` 处理器要求同步返回，整条
/// 路径（解码、`route`、`try_send`）本身就不含任何 `.await`。
#[doc(hidden)]
pub fn dispatch_notify(service: Arc<ResidentService>, payload: Bytes) -> Result<(), Reject> {
    let frame: ResidentCallFrame = wire::decode_bounded(&payload).map_err(|_| Reject::NoRoute)?;
    let entry = lookup_versioned(frame.kind, frame.version).ok_or(Reject::NoRoute)?;
    entry.erased.notify(service, frame.id, frame.call)
}

/// `KIND_RESIDENT_RELEASE` 的 owner 侧入口。
#[doc(hidden)]
pub async fn dispatch_release(service: Arc<ResidentService>, payload: Bytes) -> Bytes {
    let frame: ResidentReleaseFrame = match wire::decode_bounded(&payload) {
        Ok(frame) => frame,
        Err(_) => return encode_release(&ResidentReleaseReply::Absent),
    };
    match crate::declaration::lookup(frame.kind) {
        Some(entry) => entry.erased.release(service, frame.id).await,
        None => encode_release(&ResidentReleaseReply::Absent),
    }
}

fn lookup_versioned(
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
    let call: R::Call = match wire::decode_bounded(&call) {
        Ok(call) => call,
        Err(_) => return ResidentCallReply::Codec,
    };
    let handle = match service.route::<R>(&id) {
        Ok(RouteTarget::Local(handle)) => handle,
        Ok(RouteTarget::Foreign(_)) => return ResidentCallReply::NotOwner,
        Err(RouteError::Resident(ResidentError::NotRegistered)) => {
            return ResidentCallReply::NotRegistered
        }
        // `Bootstrapping` 与其余 `ResidentError` 一样回 `NotOwner`：远端调用
        // 方有自己的重定向预算，会照常重试，不需要本机在这里挂起连接等待。
        Err(_) => return ResidentCallReply::NotOwner,
    };
    let (reply_tx, reply_rx) = oneshot::channel();
    let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Call {
        call,
        reply: reply_tx,
    });
    if handle.inbox.try_send(envelope).is_err() {
        return ResidentCallReply::Busy;
    }
    match reply_rx.await {
        Err(_actor_gone) => ResidentCallReply::Panic,
        Ok(Ok(reply)) => encode_business_reply::<R>(&reply, reply_limit),
        Ok(Err(error)) => map_call_error::<R>(error),
    }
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
        // owner 侧 handler 自己的超时不是「不是 owner」，也没有专门的
        // wire 变体；`Busy` 是最接近的语义——可重试，不隐含 owner 切换。
        ResidentCallError::Timeout => ResidentCallReply::Busy,
        ResidentCallError::Unavailable | ResidentCallError::Closed => ResidentCallReply::NotOwner,
        ResidentCallError::NotRegistered => ResidentCallReply::NotRegistered,
    }
}

fn encode_error_bytes<R: Resident>(error: &R::Error) -> Option<Bytes> {
    wire::encode_bounded(error, R::MAX_ENCODED_REPLY_BYTES).ok()
}

/// owner 侧处理一次 `KIND_RESIDENT_NOTIFY`：全程没有 `.await`，与 fabric
/// `register_tell` 的同步处理器签名天然匹配。
pub(crate) fn accept_notify<R: Resident>(
    service: &Arc<ResidentService>,
    id: ResidentId,
    call: Bytes,
) -> Result<(), Reject> {
    let call: R::Call = wire::decode_bounded(&call).map_err(|_| Reject::TooLarge)?;
    let handle = match service.route::<R>(&id) {
        Ok(RouteTarget::Local(handle)) => handle,
        _ => return Err(Reject::NoRoute),
    };
    let envelope: ResidentEnvelope = Box::new(Envelope::<R>::Notify { call });
    match handle.inbox.try_send(envelope) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(_)) => {
            service
                .metrics()
                .record_mailbox_reject(MailboxRejectReason::Full);
            Err(Reject::Busy)
        }
        Err(TrySendError::Closed(_)) => {
            service
                .metrics()
                .record_mailbox_reject(MailboxRejectReason::Closed);
            Err(Reject::Busy)
        }
    }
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
    let digest = ResidentTable::digest_of(R::NAMESPACE, id.as_str());
    let table = service.table();
    let Some(handle) = table.get(&key, &digest) else {
        service.metrics().record_release(ReleaseOutcome::Absent);
        return ResidentReleaseReply::Absent;
    };
    let now = tokio::time::Instant::now();
    if matches!(
        service
            .placement()
            .locate_existing(&digest, &handle.verified_epoch, now),
        Locate::Local(_)
    ) {
        service.metrics().record_release(ReleaseOutcome::Retained);
        return ResidentReleaseReply::Retained;
    }
    handle.relocate.notify_one();
    let release_timeout = service.settings().placement_release_timeout;
    match tokio::time::timeout(release_timeout, table.wait_absent(&key, &digest)).await {
        Ok(()) => {
            service.metrics().record_release(ReleaseOutcome::Released);
            ResidentReleaseReply::Released
        }
        Err(_elapsed) => {
            service.metrics().record_release(ReleaseOutcome::Busy);
            ResidentReleaseReply::Busy
        }
    }
}
