//! 业务消息、应答与业务错误的自描述 CBOR 编解码，支持带默认值字段的滚动演进；外层协议帧仍采用定长紧凑的 postcard 编码。

use crate::resident::wire::WireError;
use bytes::Bytes;
use kxed_core::__private::{decode_cbor, encode_cbor_into, EncodeFailure};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::cell::Cell;

/// 超过 `limit` 立即失败，不先编码完整载荷再比长度。
pub(crate) fn encode<T: Serialize + ?Sized>(value: &T, limit: usize) -> Result<Bytes, WireError> {
    with_encoded(value, limit, Bytes::copy_from_slice)
}

/// 本机路径不跨进程，只要长度不拷出，结论与远端编码同一上限。
pub(crate) fn encoded_len<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<usize, WireError> {
    with_encoded(value, limit, <[u8]>::len)
}

thread_local! {
    static SPARE: Cell<Option<Vec<u8>>> = const { Cell::new(None) };
}

/// 编码进线程内复用的缓冲再按精确长度拷出，每次编码只分配一次；超过它的缓冲用完即释放。
const RETAINED_CAPACITY: usize = 16 * 1024;

fn with_encoded<T: Serialize + ?Sized, R>(
    value: &T,
    limit: usize,
    finish: impl FnOnce(&[u8]) -> R,
) -> Result<R, WireError> {
    let spare = SPARE
        .try_with(Cell::take)
        .ok()
        .flatten()
        .unwrap_or_default();
    match encode_cbor_into(value, spare, limit) {
        Ok(mut bytes) => {
            let result = finish(&bytes);
            if bytes.capacity() <= RETAINED_CAPACITY {
                bytes.clear();
                let _ = SPARE.try_with(|spare| spare.set(Some(bytes)));
            }
            Ok(result)
        }
        Err(EncodeFailure::TooLarge) => Err(WireError::TooLarge),
        Err(EncodeFailure::Invalid(_)) => Err(WireError::Codec),
    }
}

/// 尾随字节说明两侧类型不一致，按 `Codec` 拒绝而不是静默截断。
pub(crate) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, WireError> {
    kxed_core::__private::decode_framework_payload(|| decode_cbor(bytes)).ok_or(WireError::Codec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Before {
        room: String,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct After {
        room: String,
        #[serde(default)]
        seq: u64,
    }

    #[test]
    fn a_defaulted_field_reads_in_both_directions() {
        let old = encode(&Before { room: "r".into() }, 64).unwrap();
        assert_eq!(
            decode::<After>(&old),
            Ok(After {
                room: "r".into(),
                seq: 0
            })
        );
        let new = encode(
            &After {
                room: "r".into(),
                seq: 3,
            },
            64,
        )
        .unwrap();
        assert_eq!(decode::<Before>(&new), Ok(Before { room: "r".into() }));
    }

    #[test]
    fn limits_and_trailing_bytes_fail_with_the_wire_errors() {
        let value = After {
            room: "room".into(),
            seq: 9,
        };
        let encoded = encode(&value, 64).unwrap();
        assert_eq!(encoded_len(&value, 64), Ok(encoded.len()));
        assert_eq!(encode(&value, encoded.len() - 1), Err(WireError::TooLarge));
        assert_eq!(
            encoded_len(&value, encoded.len() - 1),
            Err(WireError::TooLarge)
        );
        let mut extended = encoded.to_vec();
        extended.push(0);
        assert_eq!(decode::<After>(&extended), Err(WireError::Codec));
        assert_eq!(decode::<u64>(&encoded), Err(WireError::Codec));
    }

    #[test]
    fn a_bignum_with_indefinite_content_is_rejected() {
        let mut high_bit = vec![0xc3, 0x5f, 0x50, 0x80];
        high_bit.extend([0; 15]);
        high_bit.push(0xff);
        for wire in [&[0xc3, 0x5f, 0xff][..], &high_bit] {
            assert_eq!(decode::<ciborium::Value>(wire), Err(WireError::Codec));
            assert_eq!(decode::<i128>(wire), Err(WireError::Codec));
        }
        assert_eq!(decode::<i64>(&[0xc3, 0x42, 0xb0, 0xff]), Ok(-0xb100));
    }

    #[test]
    fn a_task_identity_reads_back_from_a_message_and_a_call() {
        let guard = kxed_core::GuardName::new("user").unwrap();
        let who = kxed_core::Identity::new(guard, "7", "session")
            .unwrap()
            .for_task();
        let message = encode(&who, 256).unwrap();
        assert_eq!(decode::<kxed_core::TaskIdentity>(&message), Ok(who.clone()));
        let call = crate::resident::wire::encode_bounded(&who, 256).unwrap();
        assert_eq!(
            crate::resident::wire::decode_bounded::<kxed_core::TaskIdentity>(&call),
            Ok(who)
        );
    }
}
