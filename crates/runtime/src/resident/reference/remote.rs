//! `ResidentRef` 远端出站通道：编码 `ResidentCallFrame` 并经 `fabric.ask` / `tell_acked` 收发业务载荷。
//! 仅 `Redirect` 与视图变更后的 `Unreachable` 立即重选路由，背压走退避重试，`Timeout` 与 `Interrupted` 均为终局结果。

use crate::fabric::{
    AckError, AskError, Dest, FabricHandle, NodeId, KIND_RESIDENT_CALL, KIND_RESIDENT_NOTIFY,
};
use crate::resident::error::ResidentCallError;
use crate::resident::payload;
use crate::resident::wire::{self, ResidentCallFrame, ResidentCallReply};
use crate::resident::{Resident, ResidentId};
use std::time::Duration;

/// [`call`] 的单次远端调用结局，向上层屏蔽传输层与协议帧细节。
pub(super) enum RemoteCallOutcome<R: Resident> {
    Result(Result<R::Reply, ResidentCallError<R::Error>>),
    Redirect,
    /// 对端已退出、会话未建立或 Fabric 已关闭，`handle` 未执行；本机视图未变时改走退避重试以避免空耗重定向预算。
    Unreachable,
    /// 本机或对端传输层流控信用已满（`AskError::is_backpressure`），`handle` 未执行，交由外层退避重试。
    Backpressure,
}

pub(super) async fn call<R: Resident>(
    fabric: &FabricHandle,
    node: NodeId,
    id: &ResidentId,
    call: &R::Call,
    deadline: Duration,
) -> RemoteCallOutcome<R> {
    // `budget_ms` 按毫秒截断，不足 1ms 的剩余到 owner 侧就是零预算，发出去只会白占一次 ask。
    if deadline < Duration::from_millis(1) {
        return RemoteCallOutcome::Result(Err(ResidentCallError::Timeout));
    }
    let reply_limit = R::MAX_ENCODED_REPLY_BYTES as u32;
    let payload = match encode_frame::<R>(id, call, reply_limit, deadline) {
        Ok(payload) => payload,
        Err(error) => return RemoteCallOutcome::Result(Err(error)),
    };
    let dest = Dest::Node(node);
    let asked = match kxed_core::trace::current() {
        Some(trace) => {
            fabric
                .traced(trace.to_bytes())
                .ask(dest, KIND_RESIDENT_CALL, payload, deadline)
                .await
        }
        None => {
            fabric
                .ask(dest, KIND_RESIDENT_CALL, payload, deadline)
                .await
        }
    };
    outcome_of::<R>(asked)
}

pub(super) fn outcome_of<R: Resident>(
    asked: Result<bytes::Bytes, AskError>,
) -> RemoteCallOutcome<R> {
    match asked {
        Ok(bytes) => map_reply::<R>(&bytes),
        Err(AskError::Timeout) => RemoteCallOutcome::Result(Err(ResidentCallError::Timeout)),
        // 请求已发往传输层但会话在应答前断开，对端可能已执行 `handle`，交由业务按幂等性决定后续处理。
        Err(AskError::Interrupted) => {
            RemoteCallOutcome::Result(Err(ResidentCallError::Interrupted))
        }
        // 传输层 `TooLarge` 含对端应答超限，`Handler(_)` 表示对端已执行；两者均按可能已执行映射为 `ReplyUndeliverable`。
        Err(AskError::TooLarge | AskError::Handler(_)) => {
            RemoteCallOutcome::Result(Err(ResidentCallError::ReplyUndeliverable))
        }
        Err(AskError::Busy | AskError::Overloaded) => RemoteCallOutcome::Backpressure,
        Err(AskError::PeerDead | AskError::Closed | AskError::NoRoute) => {
            RemoteCallOutcome::Unreachable
        }
    }
}

pub(super) async fn notify<R: Resident>(
    fabric: &FabricHandle,
    node: NodeId,
    id: &ResidentId,
    call: &R::Call,
    deadline: Duration,
) -> Result<(), ResidentCallError<R::Error>> {
    let payload = encode_frame::<R>(id, call, 0, Duration::ZERO)?;
    let dest = Dest::Node(node);
    let acked = match kxed_core::trace::current() {
        Some(trace) => {
            fabric
                .traced(trace.to_bytes())
                .tell_acked(dest, KIND_RESIDENT_NOTIFY, payload, deadline)
                .await
        }
        None => {
            fabric
                .tell_acked(dest, KIND_RESIDENT_NOTIFY, payload, deadline)
                .await
        }
    };
    acked.map_err(map_ack_err)
}

fn encode_frame<R: Resident>(
    id: &ResidentId,
    call: &R::Call,
    reply_limit: u32,
    budget: Duration,
) -> Result<bytes::Bytes, ResidentCallError<R::Error>> {
    let call_bytes = wire::encode_bounded(call, R::MAX_ENCODED_CALL_BYTES)
        .map_err(|_| ResidentCallError::TooLarge)?;
    let frame = ResidentCallFrame {
        kind: R::KEY,
        id: id.clone(),
        call: call_bytes,
        reply_limit,
        hops: 0,
        budget_ms: u64::try_from(budget.as_millis()).unwrap_or(u64::MAX),
    };
    wire::encode_bounded(&frame, wire::MAX_PAYLOAD).map_err(|_| ResidentCallError::TooLarge)
}

/// 外层应答帧、`Ok` 载荷或 `Business` 错误解码失败时对端均可能已执行，统一映射为 `ReplyUndeliverable`；`Codec` 仅用于确定未执行的激活失败。
fn map_reply<R: Resident>(bytes: &[u8]) -> RemoteCallOutcome<R> {
    let reply: ResidentCallReply = match wire::decode_bounded(bytes) {
        Ok(reply) => reply,
        Err(_) => return RemoteCallOutcome::Result(Err(ResidentCallError::ReplyUndeliverable)),
    };
    RemoteCallOutcome::Result(match reply {
        ResidentCallReply::Ok(bytes) => wire::decode_bounded::<R::Reply>(&bytes)
            .map_err(|_| ResidentCallError::ReplyUndeliverable),
        ResidentCallReply::Business(bytes) => Err(payload::decode::<R::Error>(&bytes)
            .map(ResidentCallError::Business)
            .unwrap_or(ResidentCallError::ReplyUndeliverable)),
        ResidentCallReply::ActivateFailed(bytes) => Err(payload::decode::<R::Error>(&bytes)
            .map(ResidentCallError::Activate)
            .unwrap_or(ResidentCallError::Codec)),
        ResidentCallReply::NotOwner => return RemoteCallOutcome::Redirect,
        ResidentCallReply::NotRegistered => Err(ResidentCallError::NotRegistered),
        ResidentCallReply::Busy => Err(ResidentCallError::Busy),
        ResidentCallReply::Superseded => Err(ResidentCallError::Superseded),
        ResidentCallReply::TooLarge => Err(ResidentCallError::TooLarge),
        ResidentCallReply::Codec => Err(ResidentCallError::Codec),
        ResidentCallReply::ReplyUndeliverable => Err(ResidentCallError::ReplyUndeliverable),
        ResidentCallReply::Panic => Err(ResidentCallError::Panic),
        // 不重定向：重定向的安全性建立在 handler 尚未运行上，超时恰恰不满足。
        ResidentCallReply::Timeout => Err(ResidentCallError::Timeout),
    })
}

/// 背压与 `call` 同一口径报 `Busy`：两者都可退避重试，但「owner 过载」与「没有可用 owner」对运维是不同结论。
pub(super) fn map_ack_err<E>(error: AckError) -> ResidentCallError<E> {
    match error {
        AckError::Timeout => ResidentCallError::Timeout,
        AckError::Interrupted => ResidentCallError::Interrupted,
        AckError::TooLarge => ResidentCallError::TooLarge,
        AckError::Busy | AckError::PeerBusy | AckError::Overloaded => ResidentCallError::Busy,
        AckError::PeerDead | AckError::NoRoute | AckError::Closed => ResidentCallError::Unavailable,
    }
}
