use super::{dispatch_error_from_reject, DispatchError, DispatchFuture, DispatchRegistration};
use crate::serialization::{
    payload_encode, payload_encode_reusing, postcard_bytes_prefixed, PayloadError,
};
use crate::AppCtx;
use bytes::Bytes;
use kxed_core::audit::{current_actor, within_actor, Actor};
use kxed_runtime::fabric::AskHandlerError;
use kxed_runtime::fabric::Reject;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

#[doc(hidden)]
#[derive(Serialize, Deserialize)]
pub enum DispatchReply<T, E> {
    Ok(T),
    BusinessErr(E),
}

/// 跨进程 dispatch 帧的信封。kind 只是 u16 路由号，滚动升级期两侧同一个 kind 可能对应不同的参数形状；identity 与 version 才能证明说的是同一个函数签名。
#[doc(hidden)]
#[derive(Deserialize)]
pub struct DispatchRequest {
    pub identity: String,
    pub version: u32,
    pub payload: Bytes,
    /// 调用方的审计操作者，`None` 时以 `system` 执行。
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

/// 被拒入站帧按原因计数。只按固定原因分，带上名字或 kind 会让攻击者用伪造帧撑爆 metric 基数。
#[derive(Clone, Copy)]
enum MismatchReason {
    Decode,
    Name,
    Version,
}

const MISMATCH_REASONS: [&str; 3] = ["decode", "name", "version"];
static DISPATCH_SCHEMA_MISMATCH: [AtomicU64; 3] =
    [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// 全部 dispatch 共用一个 Fabric kind，帧头 8 字节小端是函数的 64 位键，其后是信封。
pub(crate) const DISPATCH_KEY_BYTES: usize = 8;

/// 拆出帧头的键与信封；帧短于键长时返回 `None`。
pub(crate) fn split_key(frame: &Bytes) -> Option<(u64, Bytes)> {
    let head: [u8; DISPATCH_KEY_BYTES] = frame.get(..DISPATCH_KEY_BYTES)?.try_into().ok()?;
    Some((u64::from_le_bytes(head), frame.slice(DISPATCH_KEY_BYTES..)))
}

/// 信封携带编码时的 `current_actor()`，执行侧据此恢复操作者，本机与远端执行写出同一审计列。
#[doc(hidden)]
pub fn dispatch_request_bytes(
    key: u64,
    identity: &'static str,
    version: u32,
    payload: Bytes,
) -> std::result::Result<Bytes, Reject> {
    postcard_bytes_prefixed(
        &DispatchRequestRef {
            identity,
            version,
            payload: &payload,
            actor: Some(current_actor()),
        },
        &key.to_le_bytes(),
    )
}

/// `#[dispatch]` 调用方的编码入口。超出帧上限是 413，类型本身无法编码是 500。
#[doc(hidden)]
pub fn dispatch_request<A: Serialize + ?Sized>(
    key: u64,
    identity: &'static str,
    version: u32,
    args: &A,
) -> std::result::Result<Bytes, DispatchError> {
    let payload = payload_encode(args, kxed_runtime::fabric::MAX_PAYLOAD)
        .map_err(|error| argument_error(identity, error))?;
    dispatch_request_bytes(key, identity, version, payload).map_err(dispatch_error_from_reject)
}

/// 本机选路的参数编码，结局与 `dispatch_request` 的参数编码相同，只是写进复用的缓冲区。
pub(super) fn encode_argument_into<A: Serialize + ?Sized>(
    identity: &'static str,
    args: &A,
    buffer: Vec<u8>,
) -> std::result::Result<Vec<u8>, DispatchError> {
    payload_encode_reusing(args, buffer, kxed_runtime::fabric::MAX_PAYLOAD)
        .map_err(|error| argument_error(identity, error))
}

fn argument_error(identity: &'static str, error: PayloadError) -> DispatchError {
    if exceeds_frame(identity, "argument", error) {
        DispatchError::TooLarge
    } else {
        DispatchError::Encode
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
    payload_encode(reply, kxed_runtime::fabric::MAX_PAYLOAD)
        .map_err(|error| reply_error(identity, error))
}

/// 本机选路的应答编码，结局与 `dispatch_reply_bytes` 相同，只是写进复用的缓冲区。
pub(super) fn encode_reply_into<T: Serialize, E: Serialize>(
    identity: &'static str,
    reply: &DispatchReply<T, E>,
    buffer: Vec<u8>,
) -> std::result::Result<Vec<u8>, AskHandlerError> {
    payload_encode_reusing(reply, buffer, kxed_runtime::fabric::MAX_PAYLOAD)
        .map_err(|error| reply_error(identity, error))
}

fn reply_error(identity: &'static str, error: PayloadError) -> AskHandlerError {
    if exceeds_frame(identity, "reply", error) {
        AskHandlerError::TooLarge
    } else {
        AskHandlerError::from(Bytes::from_static(b"dispatch reply encode"))
    }
}

/// 超出帧上限是调用方可预期的容量结果；其余编码失败说明类型本身不能编码，记一条 warn。
fn exceeds_frame(identity: &'static str, part: &'static str, error: PayloadError) -> bool {
    let PayloadError::Invalid(error) = error else {
        return true;
    };
    tracing::warn!(
        category = "codec",
        status = "rejected",
        identity,
        part,
        format = "cbor",
        error = %error,
        "dispatch value cannot be encoded"
    );
    false
}

pub(crate) fn render_dispatch_metrics(output: &mut String) {
    let name = "kxed_dispatch_schema_mismatch_total";
    crate::runtime::metrics::write_family(
        output,
        name,
        "counter",
        "Inbound dispatch frames refused before the handler because the envelope did not decode or named another dispatch name or version.",
    );
    for (reason, counter) in MISMATCH_REASONS.iter().zip(&DISPATCH_SCHEMA_MISMATCH) {
        let _ = writeln!(
            output,
            "{name}{{reason=\"{reason}\"}} {}",
            counter.load(Ordering::Relaxed)
        );
    }
}

/// 信封解不开、名字或 version 对不上一律拒绝，绝不把字节交给 handler：
/// 错解一份参数会让业务拿到一个从未被发送过的调用。
pub(crate) fn invoke_dispatch(
    registration: &'static DispatchRegistration,
    app: AppCtx,
    frame: Bytes,
) -> DispatchFuture {
    let Some(request) = decode_request(&frame) else {
        return schema_mismatch(MismatchReason::Decode);
    };
    if request.identity != registration.name {
        return schema_mismatch(MismatchReason::Name);
    }
    if request.version != registration.version {
        return schema_mismatch(MismatchReason::Version);
    }
    let actor = request.actor.unwrap_or_else(Actor::system);
    Box::pin(within_actor(
        actor,
        (registration.call)(app, request.payload),
    ))
}

fn decode_request(envelope: &[u8]) -> Option<DispatchRequest> {
    kxed_runtime::event::postcard_from::<DispatchRequest>(envelope)
}

/// fuzz 入口，与执行侧同一条拆键与解码路径：解出的信封重编码后解回同一份、帧头键不变；返回是否解出。
#[cfg(feature = "fuzz")]
pub(crate) fn dispatch_envelope(frame: &[u8]) -> bool {
    let frame = Bytes::copy_from_slice(frame);
    if frame.len() > kxed_runtime::fabric::MAX_PAYLOAD {
        return false;
    }
    let Some((key, envelope)) = split_key(&frame) else {
        assert!(
            frame.len() < DISPATCH_KEY_BYTES,
            "only a short frame has no key"
        );
        return false;
    };
    let Some(request) = decode_request(&envelope) else {
        return false;
    };
    let reference = DispatchRequestRef {
        identity: &request.identity,
        version: request.version,
        payload: &request.payload,
        actor: request.actor.clone(),
    };
    let encoded = postcard_bytes_prefixed(&reference, &key.to_le_bytes())
        .expect("a decoded envelope re-encodes");
    let (again_key, again) = split_key(&encoded).expect("a re-encoded frame keeps its key");
    let again = decode_request(&again).expect("a re-encoded envelope decodes");
    assert_eq!(again_key, key);
    assert_eq!(
        (&again.identity, again.version, &again.payload),
        (&request.identity, request.version, &request.payload)
    );
    assert!(
        again.actor == request.actor,
        "the actor survives a round trip"
    );
    true
}

/// 信封解码失败或函数签名不符时在 handler 执行前返回的拒绝体；调用方据此确认调用未执行。
pub(crate) const SCHEMA_MISMATCH_PAYLOAD: &[u8] = b"dispatch schema mismatch";

/// 执行侧本地期限到期的应答体：handler 可能已有副作用，调用方按超时处理且不重投。
pub(crate) const DISPATCH_TIMEOUT_PAYLOAD: &[u8] = b"dispatch timed out";

fn schema_mismatch(reason: MismatchReason) -> DispatchFuture {
    DISPATCH_SCHEMA_MISMATCH[reason as usize].fetch_add(1, Ordering::Relaxed);
    Box::pin(async {
        Err(AskHandlerError::from(Bytes::from_static(
            SCHEMA_MISMATCH_PAYLOAD,
        )))
    })
}
