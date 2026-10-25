//! 业务载荷（消息、reply、业务错误）的 CBOR 编解码。字段按名字编码，
//! 加 `#[serde(default)]` 字段或删字段的滚动升级新旧进程互通；帧与信封仍是 `wire` 的 postcard。

use crate::wire::WireError;
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::cell::Cell;
use std::io::{self, Write};

/// 超过 `limit` 立即失败，不先编码完整载荷再比长度。
pub(crate) fn encode<T: Serialize + ?Sized>(value: &T, limit: usize) -> Result<Bytes, WireError> {
    let mut writer = Capped {
        bytes: SPARE
            .try_with(Cell::take)
            .ok()
            .flatten()
            .unwrap_or_default(),
        written: 0,
        limit,
        keep: true,
    };
    let result = write(value, &mut writer).map(|()| Bytes::copy_from_slice(&writer.bytes));
    if writer.bytes.capacity() <= RETAINED_CAPACITY {
        writer.bytes.clear();
        let _ = SPARE.try_with(|spare| spare.set(Some(writer.bytes)));
    }
    result
}

thread_local! {
    static SPARE: Cell<Option<Vec<u8>>> = const { Cell::new(None) };
}

/// 编码进线程内复用的缓冲再按精确长度拷出，每次编码只分配一次；超过它的缓冲用完即释放。
const RETAINED_CAPACITY: usize = 16 * 1024;

/// `ciborium::de::from_reader` 每次解码都清零一块 4KiB 栈缓冲，热路径上占解码耗时的一半以上；
/// 线程内复用同样大小的一块，解码分支与拒绝规则不变。嵌套解码拿不到这块时各自分配。
fn with_scratch<R>(decode: impl FnOnce(&mut [u8]) -> R) -> R {
    thread_local! {
        static SCRATCH: Cell<Option<Box<[u8]>>> = const { Cell::new(None) };
    }
    let mut scratch = SCRATCH
        .try_with(Cell::take)
        .ok()
        .flatten()
        .unwrap_or_else(|| vec![0; 4096].into_boxed_slice());
    let result = decode(&mut scratch);
    let _ = SCRATCH.try_with(|spare| spare.set(Some(scratch)));
    result
}

/// 本机路径不跨进程，只计长度不分配，结论与远端编码同一上限。
pub(crate) fn encoded_len<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<usize, WireError> {
    let mut writer = Capped {
        bytes: Vec::new(),
        written: 0,
        limit,
        keep: false,
    };
    write(value, &mut writer)?;
    Ok(writer.written)
}

/// 尾随字节说明两侧类型不一致，按 `Codec` 拒绝而不是静默截断。
pub(crate) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, WireError> {
    if kxed_core::__private::has_indefinite_bignum(bytes) {
        return Err(WireError::Codec);
    }
    let mut rest = bytes;
    let value = kxed_core::__private::decode_framework_payload(|| {
        with_scratch(|scratch| ciborium::de::from_reader_with_buffer(&mut rest, scratch))
    })
    .map_err(|_| WireError::Codec)?;
    if rest.is_empty() {
        Ok(value)
    } else {
        Err(WireError::Codec)
    }
}

fn write<T: Serialize + ?Sized>(value: &T, writer: &mut Capped) -> Result<(), WireError> {
    ciborium::ser::into_writer(value, writer).map_err(|error| match error {
        ciborium::ser::Error::Io(_) => WireError::TooLarge,
        ciborium::ser::Error::Value(_) => WireError::Codec,
    })
}

struct Capped {
    bytes: Vec<u8>,
    written: usize,
    limit: usize,
    keep: bool,
}

impl Write for Capped {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let written = self
            .written
            .checked_add(data.len())
            .filter(|length| *length <= self.limit)
            .ok_or_else(|| io::Error::from(io::ErrorKind::WriteZero))?;
        if self.keep {
            self.bytes.extend_from_slice(data);
        }
        self.written = written;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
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
        let call = crate::wire::encode_bounded(&who, 256).unwrap();
        assert_eq!(
            crate::wire::decode_bounded::<kxed_core::TaskIdentity>(&call),
            Ok(who)
        );
    }
}
