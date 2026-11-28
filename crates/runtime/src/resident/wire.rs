//! 跨节点 Resident 调用、通知与释放握手的协议帧定义及有界 postcard 编解码；内嵌业务载荷采用 `payload` 模块的 CBOR 格式。

use crate::resident::ResidentId;
use bytes::{Bytes, BytesMut};
use postcard::ser_flavors::Flavor;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// 与 `crate::fabric::MAX_PAYLOAD` 保持一致；wire 帧作为 `ask` / `tell_acked` 的载荷发送，超过该尺寸在传输层同样无法发出。
#[doc(hidden)]
pub const MAX_PAYLOAD: usize = crate::fabric::MAX_PAYLOAD;

/// `KIND_RESIDENT_CALL`（ask）与 `KIND_RESIDENT_NOTIFY`（tell_acked）共用的请求帧；notify 路径不读取 `reply_limit` 与 `budget_ms`。
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidentCallFrame {
    pub kind: u64,
    pub id: ResidentId,
    pub call: Bytes,
    pub reply_limit: u32,
    /// notify 已被接收侧转发的次数；接收侧最多转发一跳以防视图不一致节点无限互转，`call` 恒为 0。
    pub hops: u8,
    /// 发送时调用方剩余的等待预算（毫秒），owner 的入站等待不超过它；采用相对时长使两端墙钟无需对齐。
    pub budget_ms: u64,
}

/// `KIND_RESIDENT_CALL` 的应答；`NotOwner` 属于正常路由分支而非传输层错误，调用方据此执行重定向。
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
    /// owner 侧 `handle` 超时：可能已产生部分副作用，调用方不得无条件自动重试；追加在末尾以固定既有变体的 postcard 编号。
    Timeout,
    /// `handle` 已执行但应答或业务错误编码失败或超限；`TooLarge` 与 `Codec` 仅用于未执行阶段的拒绝。
    ReplyUndeliverable,
}

/// `KIND_RESIDENT_RELEASE`（ask）的请求帧；请求方身份取自 Fabric 会话认证的 `NodeId`，不放入帧内。
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidentReleaseFrame {
    pub kind: u64,
    pub id: ResidentId,
}

/// `KIND_RESIDENT_RELEASE` 的四种结局（capabilities/resident/docs/RESIDENT.md 第 6 节）。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResidentReleaseOutcome {
    Released,
    Retained,
    Absent,
    Busy,
}

/// `KIND_RESIDENT_RELEASE` 的应答：包含释放结局与前任当前已发放的 fence 高水位，确保同一秒内接管方仍能发出严格递增的 fence。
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

/// wire 编解码失败原因，供调用方映射为 `ResidentCallError::{TooLarge, Codec}`。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WireError {
    TooLarge,
    Codec,
}

/// 有界编码：超出 `limit`（通常为 [`MAX_PAYLOAD`] 或 `Resident::MAX_ENCODED_*_BYTES`）时立即报错终止，不预先分配完整缓冲。
#[doc(hidden)]
pub fn encode_bounded<T: Serialize + ?Sized>(value: &T, limit: usize) -> Result<Bytes, WireError> {
    postcard::serialize_with_flavor(value, CappedBytes::new(limit)).map_err(|error| match error {
        postcard::Error::SerializeBufferFull => WireError::TooLarge,
        _ => WireError::Codec,
    })
}

/// 有界解码：先校验 [`MAX_PAYLOAD`] 字节上限，postcard 解析失败或存在尾部剩余字节均映射为 `Codec`。
#[doc(hidden)]
pub fn decode_bounded<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, WireError> {
    if bytes.len() > MAX_PAYLOAD {
        return Err(WireError::TooLarge);
    }
    match kxed_core::__private::decode_framework_payload(|| postcard::take_from_bytes(bytes)) {
        Ok((value, [])) => Ok(value),
        _ => Err(WireError::Codec),
    }
}

/// 带定长字节上限的 postcard 序列化缓冲，超出 `limit` 时立即报错终止。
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
            id,
            bytes(2048),
            any::<u32>(),
            any::<u8>(),
            any::<u64>(),
        )
            .prop_map(
                |(kind, id, call, reply_limit, hops, budget_ms)| ResidentCallFrame {
                    kind,
                    id,
                    call,
                    reply_limit,
                    hops,
                    budget_ms,
                },
            )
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

    fn round_trips<T: Serialize + DeserializeOwned + PartialEq + Debug>(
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
        fn frames_and_replies_round_trip_and_reject_trailing_bytes(
            call in call_frame(),
            reply in call_reply(),
            id in "\\PC{1,64}",
            kind in any::<u64>(),
            release in release_reply(),
        ) {
            round_trips(&call)?;
            round_trips(&reply)?;
            round_trips(&ResidentReleaseFrame { kind, id: ResidentId::new(id).unwrap() })?;
            round_trips(&release)?;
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
