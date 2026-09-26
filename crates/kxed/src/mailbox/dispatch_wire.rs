use super::dispatch::{dispatch_error_from_reject, DispatchFut, DispatchReg};
use crate::{AppErr, AskHandlerError, Bytes, Reject};
use kxed_core::audit::{as_actor, current_actor, Actor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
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
    #[serde(deserialize_with = "deserialize_actor")]
    pub actor: Option<Actor>,
}

#[derive(Serialize)]
struct DispatchRequestRef<'a> {
    identity: &'a str,
    version: u32,
    payload: &'a Bytes,
    #[serde(serialize_with = "serialize_actor")]
    actor: &'a Actor,
}

/// 与 Task 远端帧的操作者同一编码：`Option<(type, Option<id>)>`。
fn serialize_actor<S: Serializer>(actor: &&Actor, serializer: S) -> Result<S::Ok, S::Error> {
    Some((actor.actor_type(), actor.id())).serialize(serializer)
}

/// 帧来自其他进程，按本地 `Actor` 的构造规则重新校验，不信任对端的 type 与 id。
fn deserialize_actor<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Actor>, D::Error> {
    let Some((actor_type, id)) = Option::<(String, Option<String>)>::deserialize(deserializer)?
    else {
        return Ok(None);
    };
    match id {
        Some(id) => Actor::new(actor_type, id),
        None => Actor::anonymous(actor_type),
    }
    .map(Some)
    .map_err(<D::Error as serde::de::Error>::custom)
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
        actor: &current_actor(),
    })
}

/// `#[dispatch]` 调用方的编码入口。超出帧上限是 413，类型本身无法用 postcard 编码是 500。
#[doc(hidden)]
pub fn dispatch_request<A: Serialize + ?Sized>(
    identity: &'static str,
    version: u32,
    args: &A,
) -> std::result::Result<Bytes, AppErr> {
    let payload = crate::postcard_encode(args, kxed_fabric::MAX_PAYLOAD).map_err(|error| {
        if exceeds_frame(identity, "argument", &error) {
            dispatch_error_from_reject(Reject::TooLarge)
        } else {
            AppErr::message("dispatch argument encode")
        }
    })?;
    dispatch_request_bytes(identity, version, payload).map_err(dispatch_error_from_reject)
}

/// 执行侧的应答编码。只有超出帧上限才是 `TooLarge`，其余编码失败是 handler 错误（调用方 500）。
#[doc(hidden)]
pub fn dispatch_reply_bytes<T: Serialize, E: Serialize>(
    identity: &'static str,
    reply: &DispatchReply<T, E>,
) -> std::result::Result<Bytes, AskHandlerError> {
    crate::postcard_encode(reply, kxed_fabric::MAX_PAYLOAD).map_err(|error| {
        if exceeds_frame(identity, "reply", &error) {
            AskHandlerError::TooLarge
        } else {
            AskHandlerError::from(Bytes::from_static(b"dispatch reply encode"))
        }
    })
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

fn schema_mismatch() -> DispatchFut {
    DISPATCH_SCHEMA_MISMATCH.fetch_add(1, Ordering::Relaxed);
    Box::pin(async {
        Err(AskHandlerError::from(Bytes::from_static(
            b"dispatch schema mismatch",
        )))
    })
}
