//! 业务载荷（消息、reply、业务错误）的 CBOR 编解码。字段按名字编码，
//! 加 `#[serde(default)]` 字段或删字段的滚动升级新旧进程互通；帧与信封仍是 `wire` 的 postcard。

use crate::wire::WireError;
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::io::{self, Write};

/// 超过 `limit` 立即失败，不先编码完整载荷再比长度。
pub(crate) fn encode<T: Serialize + ?Sized>(value: &T, limit: usize) -> Result<Bytes, WireError> {
    let mut writer = Capped {
        bytes: Vec::with_capacity(limit.min(256)),
        written: 0,
        limit,
        keep: true,
    };
    write(value, &mut writer)?;
    Ok(Bytes::from(writer.bytes))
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
    let mut rest = bytes;
    let value = ciborium::de::from_reader(&mut rest).map_err(|_| WireError::Codec)?;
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
}
