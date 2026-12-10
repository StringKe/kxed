use crate::capped_bytes::CappedBytes;
use crate::event::{Bytes, Event, EventJsonError, Reject};
use kxed_utils::codec::BoundedBuffer;
use serde::de::DeserializeOwned;
use serde::Serialize;

/// 框架信封用的 postcard 编码；业务载荷走 [`payload_bytes`]。
pub fn postcard_bytes<T>(value: &T) -> Result<Bytes, Reject>
where
    T: Serialize + ?Sized,
{
    postcard::serialize_with_flavor::<T, _, Bytes>(
        value,
        CappedBytes::new(crate::fabric::MAX_PAYLOAD),
    )
    .map_err(|error| match error {
        postcard::Error::SerializeBufferFull => Reject::TooLarge,
        _ => Reject::Encode,
    })
}

/// 输入必须恰好用尽：`from_bytes` 会静默丢掉尾随字节，形状不符的信封要被拒绝而不是按旧形状执行。
pub fn postcard_from<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    match postcard::take_from_bytes(bytes) {
        Ok((value, [])) => Some(value),
        _ => None,
    }
}

/// 业务载荷（Event、dispatch 参数与返回值）的 CBOR 编码，上限取 Fabric 协议上限。
pub fn payload_bytes<T>(value: &T) -> Result<Bytes, Reject>
where
    T: Serialize + ?Sized,
{
    payload_bytes_capped(value, crate::fabric::MAX_PAYLOAD).map_err(|(reject, _)| reject)
}

/// `limit` 由调用方给出（UDP 数据报比 Fabric 帧小）；`Err` 带上编码器的原始错误供日志使用。
pub fn payload_bytes_capped<T>(value: &T, limit: usize) -> Result<Bytes, (Reject, String)>
where
    T: Serialize + ?Sized,
{
    use kxed_core::__private::{encode_cbor_into, EncodeFailure};
    match encode_cbor_into(value, Vec::with_capacity(limit.min(256)), limit) {
        Ok(bytes) => Ok(Bytes::from(bytes)),
        Err(EncodeFailure::TooLarge) => Err((
            Reject::TooLarge,
            "encoded value exceeds its wire limit".to_owned(),
        )),
        Err(EncodeFailure::Invalid(error)) => Err((Reject::Encode, error)),
    }
}

/// 尾随字节按解码失败处理：一帧只能携带一个值。
pub fn decode_payload<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    kxed_core::__private::decode_cbor(bytes)
}

/// Event 的编码入口：类型本身无法编码是调用方缺陷，运维只能从这条 warn 看到是哪个 Event。
#[doc(hidden)]
pub fn encode_event<E: Event>(event: &E, limit: usize) -> Result<Bytes, Reject> {
    payload_bytes_capped(event, limit).map_err(|(reject, error)| {
        if reject == Reject::Encode {
            tracing::warn!(
                category = "codec",
                status = "rejected",
                protocol = "event",
                event_name = E::NAME,
                format = "cbor",
                error = %error,
                "event value cannot be encoded"
            );
        }
        reject
    })
}

pub fn event_json_result<E: Serialize>(name: &str, event: &E) -> Result<Bytes, EventJsonError> {
    #[derive(Serialize)]
    struct EventEnvelope<'a, T> {
        kind: &'a str,
        body: &'a T,
    }

    let mut output = BoundedBuffer::new(crate::fabric::MAX_PAYLOAD);
    match serde_json::to_writer(
        &mut output,
        &EventEnvelope {
            kind: name,
            body: event,
        },
    ) {
        Ok(()) => Ok(Bytes::from(output.into_vec())),
        Err(_) if output.is_exceeded() => Err(EventJsonError::TooLarge),
        Err(error) => {
            tracing::warn!(
                category = "codec",
                status = "rejected",
                protocol = "event",
                event_name = name,
                format = "json",
                error = %error,
                "event value cannot be encoded"
            );
            Err(EventJsonError::Encode)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_payload, payload_bytes, payload_bytes_capped, postcard_from};
    use crate::event::Reject;
    use serde::{Deserialize, Serialize};

    #[test]
    fn postcard_from_rejects_trailing_bytes() {
        assert_eq!(postcard_from::<u32>(&[1]), Some(1));
        assert_eq!(postcard_from::<u32>(&[1, 0]), None);
        assert_eq!(postcard_from::<(u32, u32)>(&[1]), None);
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Before {
        room: String,
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct After {
        room: String,
        #[serde(default)]
        seq: u64,
    }

    #[test]
    fn payloads_round_trip_and_tolerate_added_and_removed_fields() {
        let old = payload_bytes(&Before { room: "a".into() }).unwrap();
        assert_eq!(
            decode_payload::<After>(&old),
            Some(After {
                room: "a".into(),
                seq: 0
            })
        );
        let new = payload_bytes(&After {
            room: "b".into(),
            seq: 7,
        })
        .unwrap();
        assert_eq!(
            decode_payload::<Before>(&new),
            Some(Before { room: "b".into() })
        );
    }

    #[test]
    fn payloads_reject_trailing_bytes_and_changed_types() {
        let mut bytes = payload_bytes(&7_u32).unwrap().to_vec();
        assert_eq!(decode_payload::<u32>(&bytes), Some(7));
        bytes.push(0);
        assert_eq!(decode_payload::<u32>(&bytes), None);
        let text = payload_bytes(&Before { room: "a".into() }).unwrap();
        assert_eq!(decode_payload::<u64>(&text), None);
    }

    #[test]
    fn a_bignum_with_indefinite_content_is_rejected() {
        let mut high_bit = vec![0xc3, 0x5f, 0x50, 0x80];
        high_bit.extend([0; 15]);
        high_bit.push(0xff);
        for wire in [&[0xc3, 0x5f, 0xff][..], &high_bit] {
            assert_eq!(decode_payload::<ciborium::Value>(wire), None);
            assert_eq!(decode_payload::<i128>(wire), None);
        }
        assert_eq!(
            decode_payload::<i64>(&[0xc3, 0x42, 0xb0, 0xff]),
            Some(-0xb100)
        );
    }

    #[test]
    fn payloads_over_the_limit_are_too_large() {
        let value = "x".repeat(64);
        assert!(matches!(
            payload_bytes_capped(&value, 16),
            Err((Reject::TooLarge, _))
        ));
        assert!(payload_bytes_capped(&value, 128).is_ok());
    }
}
