use crate::{Bytes, Event, EventJsonError, Reject};
use serde::de::DeserializeOwned;
use serde::Serialize;

/// 限长写入器：超过上限立即失败，不先编码出完整载荷再比长度。
struct BoundedBuffer {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl BoundedBuffer {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(limit.min(256)),
            limit,
            exceeded: false,
        }
    }

    fn append(&mut self, bytes: &[u8]) -> bool {
        let Some(required) = self.bytes.len().checked_add(bytes.len()) else {
            self.exceeded = true;
            return false;
        };
        if required > self.limit {
            self.exceeded = true;
            return false;
        }
        if required > self.bytes.capacity() {
            let next = self
                .bytes
                .capacity()
                .saturating_mul(2)
                .max(required)
                .min(self.limit);
            self.bytes.reserve_exact(next - self.bytes.len());
        }
        self.bytes.extend_from_slice(bytes);
        true
    }

    fn finish(self) -> Bytes {
        Bytes::from(self.bytes)
    }
}

impl postcard::ser_flavors::Flavor for BoundedBuffer {
    type Output = Vec<u8>;

    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.append(&[byte])
            .then_some(())
            .ok_or(postcard::Error::SerializeBufferFull)
    }

    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        self.append(bytes)
            .then_some(())
            .ok_or(postcard::Error::SerializeBufferFull)
    }

    fn finalize(self) -> postcard::Result<Self::Output> {
        Ok(self.bytes)
    }
}

impl std::io::Write for BoundedBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.append(bytes)
            .then_some(bytes.len())
            .ok_or_else(|| std::io::Error::other("encoded value exceeds its wire limit"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 框架信封用的 postcard 编码；业务载荷走 [`payload_bytes`]。
pub fn postcard_bytes<T>(value: &T) -> Result<Bytes, Reject>
where
    T: Serialize + ?Sized,
{
    postcard::serialize_with_flavor::<T, _, Vec<u8>>(
        value,
        BoundedBuffer::new(kxed_fabric::MAX_PAYLOAD),
    )
    .map(Bytes::from)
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
    payload_bytes_capped(value, kxed_fabric::MAX_PAYLOAD).map_err(|(reject, _)| reject)
}

/// `limit` 由调用方给出（UDP 数据报比 Fabric 帧小）；`Err` 带上编码器的原始错误供日志使用。
pub fn payload_bytes_capped<T>(value: &T, limit: usize) -> Result<Bytes, (Reject, String)>
where
    T: Serialize + ?Sized,
{
    let mut output = BoundedBuffer::new(limit);
    match ciborium::ser::into_writer(value, &mut output) {
        Ok(()) => Ok(output.finish()),
        Err(error) if output.exceeded => Err((Reject::TooLarge, error.to_string())),
        Err(error) => Err((Reject::Encode, error.to_string())),
    }
}

/// 尾随字节按解码失败处理：一帧只能携带一个值。
pub fn decode_payload<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    if kxed_core::__private::has_indefinite_bignum(bytes) {
        return None;
    }
    let mut rest = bytes;
    let value =
        with_scratch(|scratch| ciborium::de::from_reader_with_buffer(&mut rest, scratch)).ok()?;
    rest.is_empty().then_some(value)
}

/// `ciborium::de::from_reader` 每次解码都清零一块 4KiB 栈缓冲，热路径上占解码耗时的一半以上；
/// 线程内复用同样大小的一块，解码分支与拒绝规则不变。嵌套解码拿不到这块时各自分配。
fn with_scratch<R>(decode: impl FnOnce(&mut [u8]) -> R) -> R {
    thread_local! {
        static SCRATCH: std::cell::Cell<Option<Box<[u8]>>> = const { std::cell::Cell::new(None) };
    }
    let mut scratch = SCRATCH
        .try_with(std::cell::Cell::take)
        .ok()
        .flatten()
        .unwrap_or_else(|| vec![0; 4096].into_boxed_slice());
    let result = decode(&mut scratch);
    let _ = SCRATCH.try_with(|spare| spare.set(Some(scratch)));
    result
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

    let mut output = BoundedBuffer::new(kxed_fabric::MAX_PAYLOAD);
    match serde_json::to_writer(
        &mut output,
        &EventEnvelope {
            kind: name,
            body: event,
        },
    ) {
        Ok(()) => Ok(output.finish()),
        Err(_) if output.exceeded => Err(EventJsonError::TooLarge),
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
    use crate::Reject;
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
