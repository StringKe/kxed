use super::dispatch::{dispatch_error_from_reject, DispatchFut, DispatchReg};
use crate::{AppErr, AskHandlerError, Bytes, Reject};
use kxed_core::audit::{as_actor, current_actor, Actor};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

#[doc(hidden)]
#[derive(Serialize, Deserialize)]
pub enum DispatchReply<T, E> {
    Ok(T),
    BusinessErr(E),
}

/// 跨进程 dispatch 帧的信封。kind 只是 u16 路由号，滚动升级期两侧同一个 kind
/// 可能对应不同的参数形状；identity 与 version 才能证明说的是同一个函数签名。
#[doc(hidden)]
#[derive(Deserialize)]
pub struct DispatchRequest {
    pub identity: String,
    pub version: u32,
    pub payload: Bytes,
    /// 调用方的审计操作者。尾字段：旧进程的帧缺这一段时按 `None` 解出并以 `system` 执行，
    /// 新帧多出的尾字节被旧进程的解码忽略。
    #[serde(with = "kxed_core::audit::actor_wire")]
    pub actor: Option<Actor>,
}

#[derive(Serialize)]
struct DispatchRequestRef<'a> {
    identity: &'a str,
    version: u32,
    payload: &'a Bytes,
    #[serde(with = "kxed_core::audit::actor_wire")]
    actor: Option<Actor>,
}

/// identity 与 version 不匹配的入站帧计数。固定低基数：一条无标签 counter，
/// 带上 identity 或 kind 会让攻击者用伪造帧撑爆 metric 基数。
static DISPATCH_SCHEMA_MISMATCH: AtomicU64 = AtomicU64::new(0);

/// 信封携带编码时的 `current_actor()`，执行侧据此恢复操作者，本机与远端执行写出同一审计列。
#[doc(hidden)]
pub fn dispatch_request_bytes(
    identity: &'static str,
    version: u32,
    payload: Bytes,
) -> std::result::Result<Bytes, Reject> {
    crate::postcard_bytes(&DispatchRequestRef {
        identity,
        version,
        payload: &payload,
        actor: Some(current_actor()),
    })
}

/// `#[dispatch]` 调用方的编码入口。超出帧上限是 413，类型本身无法用 postcard 编码是 500。
#[doc(hidden)]
pub fn dispatch_request<A: Serialize + ?Sized>(
    identity: &'static str,
    version: u32,
    args: &A,
) -> std::result::Result<Bytes, AppErr> {
    let payload = crate::postcard_encode(args, kxed_fabric::MAX_PAYLOAD)
        .map_err(|error| argument_error(identity, &error))?;
    dispatch_request_bytes(identity, version, payload).map_err(dispatch_error_from_reject)
}

/// 本机选路的参数编码，结局与 `dispatch_request` 的参数编码相同，只是写进复用的缓冲区。
pub(super) fn encode_argument_into<A: Serialize + ?Sized>(
    identity: &'static str,
    args: &A,
    buffer: Vec<u8>,
) -> std::result::Result<Vec<u8>, AppErr> {
    crate::serialization::postcard_encode_reusing(args, buffer, kxed_fabric::MAX_PAYLOAD)
        .map_err(|error| argument_error(identity, &error))
}

fn argument_error(identity: &'static str, error: &postcard::Error) -> AppErr {
    if exceeds_frame(identity, "argument", error) {
        dispatch_error_from_reject(Reject::TooLarge)
    } else {
        AppErr::message("dispatch argument encode")
    }
}

pub(super) fn varint_len(mut value: usize) -> usize {
    let mut len = 1;
    while value >= 0x80 {
        value >>= 7;
        len += 1;
    }
    len
}

/// 执行侧的应答编码。只有超出帧上限才是 `TooLarge`，其余编码失败是 handler 错误（调用方 500）。
#[doc(hidden)]
pub fn dispatch_reply_bytes<T: Serialize, E: Serialize>(
    identity: &'static str,
    reply: &DispatchReply<T, E>,
) -> std::result::Result<Bytes, AskHandlerError> {
    crate::postcard_encode(reply, kxed_fabric::MAX_PAYLOAD)
        .map_err(|error| reply_error(identity, &error))
}

/// 本机选路的应答编码，结局与 `dispatch_reply_bytes` 相同，只是写进复用的缓冲区。
pub(super) fn encode_reply_into<T: Serialize, E: Serialize>(
    identity: &'static str,
    reply: &DispatchReply<T, E>,
    buffer: Vec<u8>,
) -> std::result::Result<Vec<u8>, AskHandlerError> {
    crate::serialization::postcard_encode_reusing(reply, buffer, kxed_fabric::MAX_PAYLOAD)
        .map_err(|error| reply_error(identity, &error))
}

fn reply_error(identity: &'static str, error: &postcard::Error) -> AskHandlerError {
    if exceeds_frame(identity, "reply", error) {
        AskHandlerError::TooLarge
    } else {
        AskHandlerError::from(Bytes::from_static(b"dispatch reply encode"))
    }
}

/// 超出帧上限是调用方可预期的容量结果；其余编码失败说明类型不支持 postcard，记一条 warn。
fn exceeds_frame(identity: &'static str, part: &'static str, error: &postcard::Error) -> bool {
    if matches!(error, postcard::Error::SerializeBufferFull) {
        return true;
    }
    tracing::warn!(
        category = "codec",
        status = "rejected",
        identity,
        part,
        error = %error,
        "dispatch value cannot be encoded with postcard"
    );
    false
}

pub(crate) fn render_dispatch_metrics(output: &mut String) {
    let _ = writeln!(output, "# TYPE kxed_dispatch_schema_mismatch_total counter");
    let _ = writeln!(
        output,
        "kxed_dispatch_schema_mismatch_total {}",
        DISPATCH_SCHEMA_MISMATCH.load(Ordering::Relaxed)
    );
}

/// 信封解不开、identity 或 version 对不上一律拒绝，绝不把字节交给 handler：
/// 错解一份参数会让业务拿到一个从未被发送过的调用。
pub(crate) fn invoke_dispatch(registration: &'static DispatchReg, frame: Bytes) -> DispatchFut {
    let Some(request) = decode_request(&frame) else {
        return schema_mismatch();
    };
    if request.identity != registration.name || request.version != registration.version {
        return schema_mismatch();
    }
    let actor = request.actor.unwrap_or_else(Actor::system);
    Box::pin(as_actor(actor, (registration.call)(request.payload)))
}

/// 旧信封缺 `actor` 尾字段，postcard 只表现为提前结束；补一个 `None` 的 0 字节再解一次。
fn decode_request(frame: &[u8]) -> Option<DispatchRequest> {
    crate::postcard_from::<DispatchRequest>(frame).or_else(|| {
        let mut padded = Vec::with_capacity(frame.len() + 1);
        padded.extend_from_slice(frame);
        padded.push(0);
        crate::postcard_from::<DispatchRequest>(&padded)
    })
}

/// 版本不符的应答体，在 handler 之前发出；旧版本进程回的是同一串字节，调用方据此确认调用未执行。
pub(super) const SCHEMA_MISMATCH_PAYLOAD: &[u8] = b"dispatch schema mismatch";

/// 执行侧本地上限到期的应答体：handler 可能已有副作用，调用方按超时处理、不重投。
pub(super) const DISPATCH_TIMEOUT_PAYLOAD: &[u8] = b"dispatch timed out";

fn schema_mismatch() -> DispatchFut {
    DISPATCH_SCHEMA_MISMATCH.fetch_add(1, Ordering::Relaxed);
    Box::pin(async {
        Err(AskHandlerError::from(Bytes::from_static(
            SCHEMA_MISMATCH_PAYLOAD,
        )))
    })
}
