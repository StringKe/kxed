//! `KIND_RESIDENT_CALL` / `_NOTIFY` / `_RELEASE`（26/27/28）的帧结构与有界
//! postcard 编解码。三个 kind 都不带 metadata 分段，路由信息全部进
//! payload；`ResidentCallFrame` 同时服务 call 与 notify。

//! 这些类型技术上是 `pub`（`#[doc(hidden)]`），只为了让
//! `capabilities/resident/tests/integration/wire.rs` 与跨 crate 边界（宏展开、facade 路由）
//! 能直接构造/编解码；不进入 `kxed_resident::prelude` 意义上的业务 API。

use crate::ResidentId;
use bytes::{Bytes, BytesMut};
use postcard::ser_flavors::Flavor;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// 与 `kxed_fabric::MAX_PAYLOAD` 保持一致；wire 帧作为 `ask`/`tell_acked`
/// 的 payload 发送，超过这个尺寸在 fabric 层也发不出去。
#[doc(hidden)]
pub const MAX_PAYLOAD: usize = kxed_fabric::MAX_PAYLOAD;

/// `KIND_RESIDENT_CALL`（ask）与 `KIND_RESIDENT_NOTIFY`（tell_acked）共用的
/// 请求帧；notify 路径不读 `reply_limit` 与 `budget_ms`。
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidentCallFrame {
    pub kind: u64,
    pub version: u32,
    pub id: ResidentId,
    pub call: Bytes,
    pub reply_limit: u32,
    /// notify 已被接收侧转发的次数；接收侧最多转发一跳，避免两个视图不一致的
    /// 进程把同一条 notify 无限互相转发。`call` 恒为 0，重定向由发起方自己做。
    pub hops: u8,
    /// 发送时调用方剩余的等待预算（毫秒），owner 的入站等待不超过它；notify 不读。
    /// 用相对时长而不是绝对时刻，两端墙钟不必对齐。
    pub budget_ms: u64,
}

/// `KIND_RESIDENT_CALL` 的应答；`NotOwner` 是正常业务分支而不是传输层错
/// 误，调用方据此重定向（docs/RESIDENT.md 第 4 节）。
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResidentCallReply {
    Ok(Bytes),
    Business(Bytes),
    ActivateFailed(Bytes),
    NotOwner,
    NotRegistered,
    Busy,
    Superseded,
    TooLarge,
    Codec,
    Panic,
    /// owner 侧 handler 超时：可能已经执行了一部分副作用，调用方不得当作
    /// `Busy` 那样无条件重试。追加在末尾，不移动既有变体的 postcard 编号。
    Timeout,
    /// handler 已执行，reply 或业务错误编码失败或超过上限；`TooLarge`/`Codec`
    /// 只留给 handler 未执行的拒绝。
    ReplyUndeliverable,
}

/// `KIND_RESIDENT_RELEASE`（ask）的请求帧；请求方身份取 Fabric 会话认证的 NodeId，
/// 不进帧，见 `service/inbound/release.rs::accept_release`。
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidentReleaseFrame {
    pub kind: u64,
    pub id: ResidentId,
}

/// `KIND_RESIDENT_RELEASE` 的四种结局（docs/RESIDENT.md 第 6 节）。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResidentReleaseOutcome {
    Released,
    Retained,
    Absent,
    Busy,
}

/// `KIND_RESIDENT_RELEASE` 的应答：结局加上前任已发放的 fence 高水位。
/// 携带 fence 是跨节点 `new_fence > old_fence` 在「两个进程的激活落在同一
/// 秒」时唯一的保证来源，四种结局都要带——`Absent` 同样可能是「刚停用完」。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidentReleaseReply {
    pub outcome: ResidentReleaseOutcome,
    pub fence: u64,
}

impl ResidentReleaseReply {
    pub fn new(outcome: ResidentReleaseOutcome, fence: u64) -> Self {
        Self { outcome, fence }
    }
}

/// wire 编解码失败的两种原因；调用方据此映射到
/// `ResidentCallError::{TooLarge,Codec}`。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WireError {
    TooLarge,
    Codec,
}

/// 有界编码：超过 `limit`（调用方通常传 [`MAX_PAYLOAD`] 或
/// `Resident::MAX_ENCODED_*_BYTES`）直接失败，不会先分配再截断。
#[doc(hidden)]
pub fn encode_bounded<T: Serialize + ?Sized>(value: &T, limit: usize) -> Result<Bytes, WireError> {
    postcard::serialize_with_flavor(value, CappedBytes::new(limit)).map_err(|error| match error {
        postcard::Error::SerializeBufferFull => WireError::TooLarge,
        _ => WireError::Codec,
    })
}

/// 有界解码：原始字节先过 [`MAX_PAYLOAD`] 门槛（防御性重复校验，fabric 传
/// 输层已经保证同一上限），postcard 解析失败或解析后仍有剩余字节一律映射成 `Codec`。
#[doc(hidden)]
pub fn decode_bounded<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, WireError> {
    if bytes.len() > MAX_PAYLOAD {
        return Err(WireError::TooLarge);
    }
    match postcard::take_from_bytes(bytes) {
        Ok((value, [])) => Ok(value),
        _ => Err(WireError::Codec),
    }
}

/// 与 `kxed_task::codec::CappedBytes` 同一形状：postcard 的 `Flavor` 直接写
/// 进定长上限的 `BytesMut`，超限立即失败而不是先分配再检查。
struct CappedBytes {
    bytes: BytesMut,
    limit: usize,
}

impl CappedBytes {
    fn new(limit: usize) -> Self {
        Self {
            bytes: BytesMut::with_capacity(limit.min(256)),
            limit,
        }
    }

    fn ensure(&self, additional: usize) -> postcard::Result<()> {
        if self
            .bytes
            .len()
            .checked_add(additional)
            .is_some_and(|length| length <= self.limit)
        {
            Ok(())
        } else {
            Err(postcard::Error::SerializeBufferFull)
        }
    }
}

impl Flavor for CappedBytes {
    type Output = Bytes;

    fn try_push(&mut self, data: u8) -> postcard::Result<()> {
        self.ensure(1)?;
        self.bytes.extend_from_slice(&[data]);
        Ok(())
    }

    fn try_extend(&mut self, data: &[u8]) -> postcard::Result<()> {
        self.ensure(data.len())?;
        self.bytes.extend_from_slice(data);
        Ok(())
    }

    fn finalize(self) -> postcard::Result<Self::Output> {
        Ok(self.bytes.freeze())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::collection::vec;
    use proptest::prelude::*;
    use std::fmt::Debug;

    fn bytes(max: usize) -> impl Strategy<Value = Bytes> {
        vec(any::<u8>(), 0..max).prop_map(Bytes::from)
    }

    fn call_frame() -> impl Strategy<Value = ResidentCallFrame> {
        let id = "\\PC{1,64}".prop_map(|id| ResidentId::new(id).unwrap());
        (
            any::<u64>(),
            any::<u32>(),
            id,
            bytes(2048),
            any::<u32>(),
            any::<u8>(),
            any::<u64>(),
        )
            .prop_map(|(kind, version, id, call, reply_limit, hops, budget_ms)| {
                ResidentCallFrame {
                    kind,
                    version,
                    id,
                    call,
                    reply_limit,
                    hops,
                    budget_ms,
                }
            })
    }

    fn call_reply() -> impl Strategy<Value = ResidentCallReply> {
        prop_oneof![
            bytes(2048).prop_map(ResidentCallReply::Ok),
            bytes(2048).prop_map(ResidentCallReply::Business),
            bytes(2048).prop_map(ResidentCallReply::ActivateFailed),
            prop::sample::select(vec![
                ResidentCallReply::NotOwner,
                ResidentCallReply::NotRegistered,
                ResidentCallReply::Busy,
                ResidentCallReply::Superseded,
                ResidentCallReply::TooLarge,
                ResidentCallReply::Codec,
                ResidentCallReply::Panic,
                ResidentCallReply::Timeout,
                ResidentCallReply::ReplyUndeliverable,
            ]),
        ]
    }

    fn release_reply() -> impl Strategy<Value = ResidentReleaseReply> {
        let outcome = prop::sample::select(vec![
            ResidentReleaseOutcome::Released,
            ResidentReleaseOutcome::Retained,
            ResidentReleaseOutcome::Absent,
            ResidentReleaseOutcome::Busy,
        ]);
        (outcome, any::<u64>())
            .prop_map(|(outcome, fence)| ResidentReleaseReply::new(outcome, fence))
    }

    fn roundtrips<T: Serialize + DeserializeOwned + PartialEq + Debug>(
        value: &T,
    ) -> Result<(), TestCaseError> {
        let encoded = encode_bounded(value, MAX_PAYLOAD)
            .map_err(|error| TestCaseError::fail(format!("{error:?}")))?;
        prop_assert_eq!(
            &decode_bounded::<T>(&encoded)
                .map_err(|error| TestCaseError::fail(format!("{error:?}")))?,
            value
        );
        let mut extended = encoded.to_vec();
        extended.push(0);
        prop_assert_eq!(decode_bounded::<T>(&extended), Err(WireError::Codec));
        Ok(())
    }

    proptest! {
        #[test]
        fn frames_and_replies_roundtrip_and_reject_trailing_bytes(
            call in call_frame(),
            reply in call_reply(),
            id in "\\PC{1,64}",
            kind in any::<u64>(),
            release in release_reply(),
        ) {
            roundtrips(&call)?;
            roundtrips(&reply)?;
            roundtrips(&ResidentReleaseFrame { kind, id: ResidentId::new(id).unwrap() })?;
            roundtrips(&release)?;
        }

        #[test]
        fn arbitrary_bytes_never_panic(input in vec(any::<u8>(), 0..4096)) {
            let _ = decode_bounded::<ResidentCallFrame>(&input);
            let _ = decode_bounded::<ResidentCallReply>(&input);
            let _ = decode_bounded::<ResidentReleaseFrame>(&input);
            let _ = decode_bounded::<ResidentReleaseReply>(&input);
        }

        #[test]
        fn encoding_never_exceeds_the_limit(call in call_frame(), limit in 0usize..4096) {
            match encode_bounded(&call, limit) {
                Ok(encoded) => prop_assert!(encoded.len() <= limit),
                Err(error) => prop_assert_eq!(error, WireError::TooLarge),
            }
        }
    }
}
