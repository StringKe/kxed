use super::{Handles, ResidentCall, ResidentReply};
use crate::resident::error::ResidentRegistrationError;
use crate::resident::wire::WireError;
use crate::resident::{Resident, ResidentCtx, ResidentFuture};
use bytes::Bytes;
use serde::de::DeserializeOwned;
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::LazyLock;

/// 处理函数的失败：业务错误装箱后在 `dispatch_message` 里还原成 `R::Error`。
#[doc(hidden)]
pub enum HandleFailure {
    Business(Box<dyn Any + Send>),
    ReplyEncode(WireError),
}

#[doc(hidden)]
pub type ErasedHandle = for<'a> fn(
    &'a mut (dyn Any + Send),
    ResidentCall,
    &'a ResidentCtx,
) -> ResidentFuture<'a, Result<Bytes, HandleFailure>>;

/// `#[kxed::handles]` 为每个 `impl Handles<M> for R` 提交一条。
#[doc(hidden)]
pub struct MessageHandlerRegistration {
    pub resident: fn() -> TypeId,
    pub resident_name: &'static str,
    pub key: u64,
    pub message: &'static str,
    /// 消息与 reply 类型的形状指纹，按消息键拼进 Resident 的 wire 形状。
    pub shape: u64,
    pub decodes: fn(&[u8]) -> Option<Box<dyn Any + Send>>,
    pub handle: ErasedHandle,
}

inventory::collect!(MessageHandlerRegistration);

/// 每次调用都要查一次：有序表上二分只比较定长键，比按 SipHash 散列 `(TypeId, u64)` 便宜。
static HANDLERS: LazyLock<Vec<((TypeId, u64), &'static MessageHandlerRegistration)>> =
    LazyLock::new(|| {
        let mut handlers: Vec<_> = inventory::iter::<MessageHandlerRegistration>
            .into_iter()
            .map(|reg| (((reg.resident)(), reg.key), reg))
            .collect();
        handlers.sort_unstable_by_key(|(key, _)| *key);
        handlers
    });

fn handler<R: Resident>(key: u64) -> Option<&'static MessageHandlerRegistration> {
    let wanted = (TypeId::of::<R>(), key);
    HANDLERS
        .binary_search_by_key(&wanted, |(key, _)| *key)
        .ok()
        .map(|index| HANDLERS[index].1)
}

/// 同一 Resident 的两种消息派生出同一个键（同名类型）时启动失败，而不是让后登记的那个静默覆盖。
pub fn validate_handlers() -> Result<(), ResidentRegistrationError> {
    let mut seen: HashMap<(TypeId, u64), &'static MessageHandlerRegistration> = HashMap::new();
    for reg in inventory::iter::<MessageHandlerRegistration> {
        if let Some(first) = seen.insert(((reg.resident)(), reg.key), reg) {
            return Err(ResidentRegistrationError::DuplicateMessage {
                name: reg.resident_name,
                first: first.message,
                second: reg.message,
            });
        }
    }
    Ok(())
}

/// 入站帧在进 mailbox 之前核对：本机登记了这个消息键，且消息体能解出来；解出的消息随调用交给 actor。
pub fn accepts_message<R: Resident>(call: &ResidentCall) -> bool {
    let Some(message) = handler::<R>(call.key).and_then(|reg| (reg.decodes)(&call.body)) else {
        return false;
    };
    call.decoded.store(message);
    true
}

/// `#[resident]` 生成的 `Resident::handle` 实现体。入站帧已经过 [`accepts_message`]，本机调用的消息由同一 binary 编码，找不到处理函数或解不开只可能是框架缺陷。
pub async fn dispatch_message<R: Resident>(
    resident: &mut R,
    call: ResidentCall,
    ctx: &ResidentCtx,
) -> Result<ResidentReply, R::Error> {
    let reg = handler::<R>(call.key).unwrap_or_else(|| {
        panic!(
            "resident {} has no handler for message key {}",
            R::NAME,
            call.key
        )
    });
    match (reg.handle)(resident, call, ctx).await {
        Ok(body) => Ok(ResidentReply(Ok(body))),
        Err(HandleFailure::ReplyEncode(reason)) => Ok(ResidentReply(Err(reason))),
        Err(HandleFailure::Business(error)) => Err(*error
            .downcast::<R::Error>()
            .unwrap_or_else(|_| panic!("resident {} business error type mismatch", R::NAME))),
    }
}

/// `#[kxed::handles]` 登记的处理函数：取准入时解出的消息（本地调用按消息体解码）、调用 `Handles<M>::handle`，再按 `MAX_ENCODED_REPLY_BYTES` 编码 reply，超限时编码到上限即停。
pub fn erased_handle<'a, R, M>(
    resident: &'a mut (dyn Any + Send),
    call: ResidentCall,
    ctx: &'a ResidentCtx,
) -> ResidentFuture<'a, Result<Bytes, HandleFailure>>
where
    R: Handles<M>,
    M: DeserializeOwned + Send + 'static,
{
    Box::pin(async move {
        let resident = resident
            .downcast_mut::<R>()
            .expect("handler registered for this Resident type");
        let decoded = call
            .decoded
            .take()
            .and_then(|message| message.downcast::<M>().ok());
        let message: M = match decoded {
            Some(message) => *message,
            None => crate::resident::payload::decode(&call.body).unwrap_or_else(|_| {
                panic!(
                    "resident {} message passed admission but failed to decode",
                    R::NAME
                )
            }),
        };
        match <R as Handles<M>>::handle(resident, message, ctx).await {
            Ok(reply) => crate::resident::payload::encode(&reply, R::MAX_ENCODED_REPLY_BYTES)
                .map_err(HandleFailure::ReplyEncode),
            Err(error) => Err(HandleFailure::Business(Box::new(error))),
        }
    })
}

/// Resident 的形状指纹，只用于诊断：基础指纹按消息键升序拼上每种消息的指纹，增删消息或改 reply 都会改变它。
pub fn resident_wire_shape(name: &str, base: u64) -> u64 {
    let mut messages: Vec<(u64, u64)> = inventory::iter::<MessageHandlerRegistration>
        .into_iter()
        .filter(|reg| reg.resident_name == name)
        .map(|reg| (reg.key, reg.shape))
        .collect();
    messages.sort_unstable();
    let mut bytes = base.to_le_bytes().to_vec();
    for (key, shape) in messages {
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&shape.to_le_bytes());
    }
    kxed_core::fnv1a64(&bytes)
}

/// `#[kxed::handles]` 注册的入站预解码入口，解码结果装箱存入调用载荷供 actor 直接消费。
#[doc(hidden)]
pub fn decodes<M: DeserializeOwned + Send + 'static>(body: &[u8]) -> Option<Box<dyn Any + Send>> {
    let message: M = crate::resident::payload::decode(body).ok()?;
    Some(Box::new(message))
}
