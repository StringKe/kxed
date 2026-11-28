use super::guard::run_local_until;
use super::wire::{
    encode_argument_into, encode_reply_into, varint_len, DispatchReply, DISPATCH_KEY_BYTES,
};
use super::{local_handler_error, DispatchError, DispatchRoute};
use bytes::Bytes;
use kxed_core::audit::{current_actor, within_actor, Actor};
use kxed_runtime::fabric::AskHandlerError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::cell::Cell;
use std::future::Future;
use std::pin::pin;

thread_local! {
    static SPARE_BUFFER: Cell<Option<Vec<u8>>> = const { Cell::new(None) };
}

/// 超过它的缓冲区用完即释放，每个线程只常驻轻量调用需要的一块。
const RETAINED_CAPACITY: usize = 16 * 1024;

/// `#[dispatch]` 选中本机时的执行入口。参数与应答仍经一次编解码往返，信封只判定长度：
/// 帧上限、编码失败、解码失败、panic 收口与操作者作用域都和远端执行相同，省掉的是信封编解码与操作者 wire。
/// 参数在返回 future 之前同步编码，future 不借用 `args`，调用方 future 的 `Send` 不受参数类型影响。
#[doc(hidden)]
pub fn dispatch_local_until<A, T, E, F, Fut>(
    route: DispatchRoute,
    identity: &'static str,
    version: u32,
    args: &A,
    deadline: tokio::time::Instant,
    call: F,
) -> impl Future<Output = std::result::Result<T, E>> + use<A, T, E, F, Fut>
where
    A: Serialize + DeserializeOwned,
    T: Serialize + DeserializeOwned,
    E: Serialize + DeserializeOwned + From<DispatchError>,
    F: FnOnce(A) -> Fut,
    Fut: Future<Output = std::result::Result<T, E>>,
{
    let prepared = local_request_payload(identity, version, args).map_err(E::from);
    async move {
        let (payload, actor) = prepared?;
        let execution = pin!(Some(within_actor(actor, async move {
            let decoded =
                kxed_core::__private::decode_framework_payload(|| decode_recycled::<A>(payload))
                    .ok_or_else(|| AskHandlerError::from(Bytes::from_static(b"decode")))?;
            let reply = match call(decoded).await {
                Ok(value) => DispatchReply::Ok(value),
                Err(error) => DispatchReply::BusinessErr(error),
            };
            encode_reply_into(identity, &reply, take_buffer())
        })));
        let outcome = run_local_until(&route.runtime, identity, execution, deadline).await;
        drop(route);
        match outcome {
            Ok(Ok(reply)) => match decode_recycled::<DispatchReply<T, E>>(reply) {
                Some(DispatchReply::Ok(value)) => Ok(value),
                Some(DispatchReply::BusinessErr(error)) => Err(error),
                None => Err(E::from(DispatchError::ReplyUndecodable)),
            },
            Ok(Err(error)) => Err(E::from(local_handler_error(error))),
            Err(error) => Err(E::from(error.into_dispatch())),
        }
    }
}

/// 调用方编码：参数照常编码，信封只算长度，超限结局与 `dispatch_request` 相同。
/// 返回的操作者就是信封会携带的那个，执行侧据此建立同样的作用域。
fn local_request_payload<A: Serialize + ?Sized>(
    identity: &'static str,
    version: u32,
    args: &A,
) -> std::result::Result<(Vec<u8>, Actor), DispatchError> {
    let payload = encode_argument_into(identity, args, take_buffer())?;
    let actor = current_actor();
    if envelope_len(identity, version, payload.len(), &actor) > kxed_runtime::fabric::MAX_PAYLOAD {
        recycle(payload);
        return Err(DispatchError::TooLarge);
    }
    Ok((payload, actor))
}

/// 与 `dispatch_request_bytes` 编出的帧等长：键头之后，str 与 bytes 是 varint 长度加正文，u32 是 varint，操作者按 `actor_wire` 编为 `Some((type, Option<id>))`。
pub(super) fn envelope_len(
    identity: &str,
    version: u32,
    payload_len: usize,
    actor: &Actor,
) -> usize {
    let prefixed = |len: usize| varint_len(len) + len;
    let id = actor.id().map_or(1, |id| 1 + prefixed(id.len()));
    DISPATCH_KEY_BYTES
        + prefixed(identity.len())
        + varint_len(version as usize)
        + prefixed(payload_len)
        + 1
        + prefixed(actor.actor_type().len())
        + id
}

/// 远端执行侧的参数解码：与 Task、Resident payload 同一规则，参数里的 `TaskIdentity` 只在这里能解出。
#[doc(hidden)]
pub fn decode_dispatch_args<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    kxed_core::__private::decode_framework_payload(|| {
        kxed_runtime::event::decode_payload::<T>(bytes)
    })
}

pub(super) fn decode_recycled<T: DeserializeOwned>(buffer: Vec<u8>) -> Option<T> {
    let decoded = kxed_runtime::event::decode_payload::<T>(&buffer);
    recycle(buffer);
    decoded
}

/// 取走而不是借用：同一线程上嵌套或交错的调用拿不到这块时各自分配，不会共用一块缓冲区。
pub(super) fn take_buffer() -> Vec<u8> {
    SPARE_BUFFER
        .try_with(Cell::take)
        .ok()
        .flatten()
        .unwrap_or_else(|| Vec::with_capacity(256))
}

fn recycle(buffer: Vec<u8>) {
    if buffer.capacity() <= RETAINED_CAPACITY {
        // 线程退出期间 thread local 已销毁，缓冲区随闭包释放即可。
        let _ = SPARE_BUFFER.try_with(|spare| spare.set(Some(buffer)));
    }
}

#[cfg(test)]
mod tests {
    use super::envelope_len;
    use kxed_core::audit::{within_actor, Actor};

    /// 本机路径不构造信封，帧上限判定全靠这个长度与真实信封逐字节一致。
    #[tokio::test]
    async fn the_computed_envelope_length_matches_the_encoded_envelope() {
        let actors = [
            Actor::system(),
            Actor::new("admin", "42").expect("actor"),
            Actor::new("user", "7".repeat(200)).expect("actor"),
            Actor::anonymous("guest").expect("actor"),
        ];
        let identities = [0, 2, 127, 128, 300]
            .map(|len| -> &'static str { Box::leak("m".repeat(len).into_boxed_str()) });
        let lengths = [0, 1, 127, 128, 16_383, 16_384, 60_000];
        for actor in actors {
            for identity in identities {
                for version in [0, 1, 127, 128, u32::MAX] {
                    for len in lengths {
                        let payload = bytes::Bytes::from(vec![0; len]);
                        let frame = within_actor(actor.clone(), async {
                            super::super::dispatch_request_bytes(7, identity, version, payload)
                                .expect("envelope under the frame limit")
                        })
                        .await;
                        assert_eq!(
                            envelope_len(identity, version, len, &actor),
                            frame.len(),
                            "{identity:?} v{version} len {len} {actor:?}"
                        );
                    }
                }
            }
        }
    }
}
