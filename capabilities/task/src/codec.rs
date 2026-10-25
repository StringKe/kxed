//! 两套编码：框架自己的 wire 帧与持久信封用 postcard（紧凑、容量可预算），
//! 业务载荷（Task 输入、结果、业务错误、reducer 状态）用 CBOR，按字段名编码，兼容性只按 serde 规则判断。

use bytes::{BufMut, Bytes, BytesMut};
use postcard::ser_flavors::Flavor;
use serde::de::DeserializeOwned;
use serde::Serialize;

pub(crate) fn encode_bounded<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<Bytes, postcard::Error> {
    postcard::serialize_with_flavor(value, CappedBytes::new(limit))
}

/// postcard 解完一个值就停，剩余字节说明两侧类型不一致，按编码错误拒绝而不是静默截断。
pub(crate) fn decode_bounded<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, postcard::Error> {
    let (value, rest) = postcard::take_from_bytes(bytes)?;
    if !rest.is_empty() {
        return Err(postcard::Error::DeserializeBadEncoding);
    }
    Ok(value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PayloadError {
    /// 编码结果超过调用方给的上限；写到上限就停，不先编完整个载荷再比长度。
    TooLarge,
    /// 值无法编码，或字节解不成目标类型（字段类型变了、未知枚举变体、尾随字节、内容不定长的 bignum）。
    Invalid,
}

pub(crate) fn encode_payload<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<Bytes, PayloadError> {
    let mut writer = CappedWriter {
        bytes: BytesMut::with_capacity(limit.min(256)),
        limit,
        overflowed: false,
    };
    match ciborium::ser::into_writer(value, &mut writer) {
        Ok(()) => Ok(writer.bytes.freeze()),
        Err(_) if writer.overflowed => Err(PayloadError::TooLarge),
        Err(_) => Err(PayloadError::Invalid),
    }
}

/// 业务载荷只来自本应用写下的 Task 记录，所以 `TaskIdentity` 只在这里能解出。
pub(crate) fn decode_payload<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, PayloadError> {
    if has_indefinite_bignum(bytes) {
        return Err(PayloadError::Invalid);
    }
    let mut reader = bytes;
    let value = kxed_core::__private::decode_framework_payload(|| {
        with_scratch(|scratch| ciborium::de::from_reader_with_buffer(&mut reader, scratch))
    })
    .map_err(|_| PayloadError::Invalid)?;
    if !reader.is_empty() {
        return Err(PayloadError::Invalid);
    }
    Ok(value)
}

/// ciborium 把内容不定长的 bignum（tag 2/3）按 `deserialize_any` 读成 `Tag`，重编码为定长后再读却成了整数，
/// 16 字节且最高位为 1 的负数第二次还解不开，往返一次值就变；本仓库的编码器只写定长，所以整份载荷拒绝。
fn has_indefinite_bignum(bytes: &[u8]) -> bool {
    use ciborium_ll::{Decoder, Header};
    let tag_then_indefinite = |pair: &[u8]| matches!(pair, [0x02 | 0x03 | 0xc2 | 0xc3, 0x5f]);
    if !bytes.windows(2).any(tag_then_indefinite) {
        return false;
    }
    let mut rest = bytes;
    let mut after_bignum_tag = false;
    while !rest.is_empty() {
        let mut decoder = Decoder::from(rest);
        let Ok(header) = decoder.pull() else {
            return false;
        };
        let content = match header {
            Header::Bytes(None) if after_bignum_tag => return true,
            Header::Bytes(Some(length)) | Header::Text(Some(length)) => length,
            _ => 0,
        };
        after_bignum_tag = matches!(header, Header::Tag(2 | 3));
        let next = decoder.offset().checked_add(content);
        let Some(remaining) = next.and_then(|end| rest.get(end..)) else {
            return false;
        };
        rest = remaining;
    }
    false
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

struct CappedWriter {
    bytes: BytesMut,
    limit: usize,
    overflowed: bool,
}

impl std::io::Write for CappedWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let fits = self
            .bytes
            .len()
            .checked_add(data.len())
            .is_some_and(|length| length <= self.limit);
        if !fits {
            self.overflowed = true;
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        self.bytes.put_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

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
    use super::{decode_bounded, decode_payload, encode_payload, PayloadError};

    #[test]
    fn trailing_bytes_are_rejected() {
        let mut wire = postcard::to_stdvec(&(7u32, 9u16)).unwrap();
        assert_eq!(decode_bounded::<(u32, u16)>(&wire), Ok((7, 9)));
        wire.push(0);
        assert_eq!(
            decode_bounded::<(u32, u16)>(&wire),
            Err(postcard::Error::DeserializeBadEncoding)
        );
        let mut payload = encode_payload(&(7u32, 9u16), 64).unwrap().to_vec();
        payload.push(0);
        assert_eq!(
            decode_payload::<(u32, u16)>(&payload),
            Err(PayloadError::Invalid)
        );
    }

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct Before {
        room: String,
    }

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct After {
        room: String,
        #[serde(default)]
        seq: u64,
    }

    #[test]
    fn an_added_defaulted_field_reads_both_ways() {
        let old = encode_payload(&Before { room: "a".into() }, 64).unwrap();
        assert_eq!(
            decode_payload::<After>(&old),
            Ok(After {
                room: "a".into(),
                seq: 0
            })
        );
        let new = encode_payload(
            &After {
                room: "b".into(),
                seq: 3,
            },
            64,
        )
        .unwrap();
        assert_eq!(
            decode_payload::<Before>(&new),
            Ok(Before { room: "b".into() })
        );
    }

    #[test]
    fn a_changed_field_type_fails_instead_of_misreading() {
        let wire = encode_payload(&("x", 1u8), 64).unwrap();
        assert_eq!(
            decode_payload::<(u64, u8)>(&wire),
            Err(PayloadError::Invalid)
        );
    }

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct PublishPost {
        who: kxed_core::TaskIdentity,
        post: u64,
    }

    #[test]
    fn a_task_identity_reads_back_from_the_payload_but_not_from_json() {
        let who =
            kxed_core::Identity::new(kxed_core::GuardName::new("user").unwrap(), "7", "session")
                .unwrap();
        let task = PublishPost {
            who: who.for_task(),
            post: 3,
        };
        let wire = encode_payload(&task, 512).unwrap();
        assert_eq!(decode_payload::<PublishPost>(&wire), Ok(task));
        let body = r#"{"who":{"guard":"user","subject":"1","tenant":null,"scheme":"session","metadata":[]},"post":3}"#;
        assert!(serde_json::from_str::<PublishPost>(body).is_err());
    }

    #[test]
    fn a_bignum_with_indefinite_content_is_rejected() {
        let mut high_bit = vec![0xc3, 0x5f, 0x50, 0x80];
        high_bit.extend([0; 15]);
        high_bit.push(0xff);
        for wire in [
            &[0xc3, 0x5f, 0xff][..],
            &[0xd8, 0x03, 0x5f, 0xff],
            &[0xc7, 0xc2, 0x5f, 0x41, 0x01, 0xff],
            &high_bit,
        ] {
            assert_eq!(
                decode_payload::<ciborium::Value>(wire),
                Err(PayloadError::Invalid)
            );
            assert_eq!(decode_payload::<i128>(wire), Err(PayloadError::Invalid));
        }
    }

    #[test]
    fn definite_bignums_and_byte_content_still_decode() {
        assert_eq!(decode_payload::<i64>(&[0xc3, 0x40]), Ok(-1));
        assert_eq!(decode_payload::<u64>(&[0xc2, 0x42, 0x00, 0x07]), Ok(7));
        let content = decode_payload::<bytes::Bytes>(&[0x42, 0x02, 0x5f]);
        assert_eq!(content.as_deref(), Ok(&[0x02, 0x5f][..]));
        let nested = [0x82, 0x02, 0x5f, 0x41, 0x09, 0xff];
        let value = decode_payload::<ciborium::Value>(&nested).unwrap();
        assert_eq!(
            encode_payload(&value, 64).unwrap()[..],
            [0x82, 0x02, 0x41, 0x09]
        );
    }

    #[test]
    fn the_limit_stops_encoding_at_the_bound() {
        let text = "x".repeat(100);
        assert_eq!(encode_payload(&text, 64), Err(PayloadError::TooLarge));
        let fitted = encode_payload(&text, 102).unwrap();
        assert_eq!(decode_payload::<String>(&fitted), Ok(text));
    }
}
