//! `ResidentRef` 出站的远端半：编码 `ResidentCallFrame`、走 `fabric.ask` /
//! `tell_acked`，再解回业务类型。只有 [`RemoteCallOutcome::Redirect`] 值得立刻重新 `route`，
//! 不可达在视图变了时才重新 `route`，背压退避后重试；`Timeout` 与 `Interrupted` 永远是终局。

use crate::error::ResidentCallError;
use crate::payload;
use crate::wire::{self, ResidentCallFrame, ResidentCallReply};
use crate::{Resident, ResidentId};
use kxed_fabric::{
    AckError, AskError, Dest, FabricHandle, NodeId, KIND_RESIDENT_CALL, KIND_RESIDENT_NOTIFY,
};
use std::time::Duration;

/// [`call`] 的结局：终局结果、owner 回 `NotOwner`、对端不可达，或传输层背压。
/// 四者的判别只发生在这一层，`reference` 的重定向循环不解释任何 wire 细节。
pub(super) enum RemoteCallOutcome<R: Resident> {
    Result(Result<R::Reply, ResidentCallError<R::Error>>),
    Redirect,
    /// 对端已退休、session 未建立或 Fabric 已关闭，handler 未执行。与 `Redirect` 相同：本机视图没变时
    /// 重新 `route` 仍选中同一个节点，零等待重定向只会耗光预算，调用方据此改走退避。
    Unreachable,
    /// 本机或对端的 peer credit、在途上限已满（`AskError::is_backpressure`），handler 未执行。
    /// 视图没变时重新 `route` 只会立刻撞上同一个饱和节点，所以交给退避重试而不是重定向。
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
        // 请求已交给传输层，session 在应答前关闭：owner 可能已经执行过 handler，
        // 重发会把一次业务副作用变成两次，只能交给业务按幂等性决定。
        Err(AskError::Interrupted) => {
            RemoteCallOutcome::Result(Err(ResidentCallError::Interrupted))
        }
        // fabric 的 `TooLarge` 包含 owner 执行后应答超限，按 `AskError::may_have_executed` 视为可能已执行；
        // `Handler(_)` 说明 owner 侧运行过。两者都不能报成「未执行」的 `TooLarge`/`Codec`。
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

/// 应答解不开时无法证明 owner 没有执行，`Ok`/`Business` 解不开时 owner 已经执行，
/// 三者都报 `ReplyUndeliverable`；`Codec` 只留给确定未执行的 activate 错误。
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
