//! `ResidentRef` 出站的远端半：编码 `ResidentCallFrame`、走 `fabric.ask` /
//! `tell_acked`，再解回业务类型。只有 [`RemoteCallOutcome::Redirect`] 值得
//! 重新 `route`；`Timeout` 与 `Interrupted` 不证明 owner 没有执行，永远是终局。

use crate::error::ResidentCallError;
use crate::wire::{self, ResidentCallFrame, ResidentCallReply};
use crate::{Resident, ResidentId};
use kxed_fabric::{
    AckErr, AskErr, Dest, FabricHandle, NodeId, KIND_RESIDENT_CALL, KIND_RESIDENT_NOTIFY,
};
use std::time::Duration;

/// [`call`] 的结局：要么是这次 `ResidentRef::call` 的终局结果，要么是「视
/// 图已经变了，回去重新 `route`」的信号——两者的判别只发生在这一层，
/// `reference.rs` 的重定向循环不解释任何 wire 细节。
pub(super) enum RemoteCallOutcome<R: Resident> {
    Result(Result<R::Reply, ResidentCallError<R::Error>>),
    Redirect,
}

pub(super) async fn call<R: Resident>(
    fabric: &FabricHandle,
    node: NodeId,
    id: &ResidentId,
    call: &R::Call,
    deadline: Duration,
) -> RemoteCallOutcome<R> {
    let payload = match encode_frame::<R>(id, call, R::MAX_ENCODED_REPLY_BYTES as u32) {
        Ok(payload) => payload,
        Err(error) => return RemoteCallOutcome::Result(Err(error)),
    };
    match fabric
        .ask(Dest::Node(node), KIND_RESIDENT_CALL, payload, deadline)
        .await
    {
        Ok(bytes) => map_reply::<R>(&bytes),
        Err(AskErr::Timeout) => RemoteCallOutcome::Result(Err(ResidentCallError::Timeout)),
        // 请求已交给传输层，session 在应答前关闭：owner 可能已经执行过 handler，
        // 重发会把一次业务副作用变成两次，只能交给业务按幂等性决定。
        Err(AskErr::Interrupted) => RemoteCallOutcome::Result(Err(ResidentCallError::Interrupted)),
        // `Handler(_)` 意味着 owner 侧 handler 确实运行过并显式出错；这个
        // kind 的 owner handler（`dispatch_call`）从不产生这个变体，出现即
        // 是异常，不重定向（重定向的安全性恰恰建立在 handler 尚未运行上）。
        Err(AskErr::Handler(_)) => RemoteCallOutcome::Result(Err(ResidentCallError::Codec)),
        // Busy/Overloaded/PeerDead/Closed/NoRoute/TooLarge 都是发送前的拒绝
        // （fabric 保证这些变体只在请求离开本机之前产生），重定向安全。
        Err(
            AskErr::Busy
            | AskErr::Overloaded
            | AskErr::PeerDead
            | AskErr::Closed
            | AskErr::NoRoute
            | AskErr::TooLarge,
        ) => RemoteCallOutcome::Redirect,
    }
}

pub(super) async fn notify<R: Resident>(
    fabric: &FabricHandle,
    node: NodeId,
    id: &ResidentId,
    call: R::Call,
    deadline: Duration,
) -> Result<(), ResidentCallError<R::Error>> {
    let payload = encode_frame::<R>(id, &call, 0)?;
    fabric
        .tell_acked(Dest::Node(node), KIND_RESIDENT_NOTIFY, payload, deadline)
        .await
        .map_err(map_ack_err)
}

fn encode_frame<R: Resident>(
    id: &ResidentId,
    call: &R::Call,
    reply_limit: u32,
) -> Result<bytes::Bytes, ResidentCallError<R::Error>> {
    let call_bytes = wire::encode_bounded(call, R::MAX_ENCODED_CALL_BYTES)
        .map_err(|_| ResidentCallError::TooLarge)?;
    let frame = ResidentCallFrame {
        kind: R::KIND,
        version: R::VERSION,
        id: id.clone(),
        call: call_bytes,
        reply_limit,
        hops: 0,
    };
    wire::encode_bounded(&frame, wire::MAX_PAYLOAD).map_err(|_| ResidentCallError::TooLarge)
}

fn map_reply<R: Resident>(bytes: &[u8]) -> RemoteCallOutcome<R> {
    let reply: ResidentCallReply = match wire::decode_bounded(bytes) {
        Ok(reply) => reply,
        Err(_) => return RemoteCallOutcome::Result(Err(ResidentCallError::Codec)),
    };
    RemoteCallOutcome::Result(match reply {
        ResidentCallReply::Ok(bytes) => {
            wire::decode_bounded::<R::Reply>(&bytes).map_err(|_| ResidentCallError::Codec)
        }
        ResidentCallReply::Business(bytes) => Err(wire::decode_bounded::<R::Error>(&bytes)
            .map(ResidentCallError::Business)
            .unwrap_or(ResidentCallError::Codec)),
        ResidentCallReply::ActivateFailed(bytes) => Err(wire::decode_bounded::<R::Error>(&bytes)
            .map(ResidentCallError::Activate)
            .unwrap_or(ResidentCallError::Codec)),
        ResidentCallReply::NotOwner => return RemoteCallOutcome::Redirect,
        ResidentCallReply::NotRegistered => Err(ResidentCallError::NotRegistered),
        ResidentCallReply::Busy => Err(ResidentCallError::Busy),
        ResidentCallReply::Superseded => Err(ResidentCallError::Superseded),
        ResidentCallReply::TooLarge => Err(ResidentCallError::TooLarge),
        ResidentCallReply::Codec => Err(ResidentCallError::Codec),
        ResidentCallReply::Panic => Err(ResidentCallError::Panic),
        // 不重定向：重定向的安全性建立在 handler 尚未运行上，超时恰恰不满足。
        ResidentCallReply::Timeout => Err(ResidentCallError::Timeout),
    })
}

fn map_ack_err<E>(error: AckErr) -> ResidentCallError<E> {
    match error {
        AckErr::Timeout => ResidentCallError::Timeout,
        AckErr::Interrupted => ResidentCallError::Interrupted,
        AckErr::TooLarge => ResidentCallError::TooLarge,
        AckErr::Busy | AckErr::Overloaded | AckErr::PeerDead | AckErr::NoRoute | AckErr::Closed => {
            ResidentCallError::Unavailable
        }
    }
}
