use bytes::{Bytes, BytesMut};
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

/// 尾部追加过字段的 wire 类型的解码入口：滚动升级期旧进程发来的帧缺那几段，
/// postcard 只表现为提前结束。`Option::None`、`u64` 的 0 与 `bool` 的 false 都
/// 编码成单个 0 字节，逐个补零重解即可，而不是让升级窗口内的旧帧整批失败。
pub(crate) fn decode_optional_tail<T: DeserializeOwned>(
    bytes: &[u8],
) -> Result<T, postcard::Error> {
    let first = match postcard::from_bytes(bytes) {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    for padding in 1..=MAX_ZERO_TAIL_PADDING {
        let mut padded = Vec::with_capacity(bytes.len() + padding);
        padded.extend_from_slice(bytes);
        padded.extend(std::iter::repeat_n(0, padding));
        if let Ok(value) = postcard::from_bytes(&padded) {
            return Ok(value);
        }
    }
    Err(first)
}

/// 当前 wire 类型最多一次性追加四个零字节可还原的尾字段（`RemoteExecuteRequest` 的 `affinity`、`actor`、
/// `attempt_deadline_unix_millis` 与 `trace`，`CronAdmitRequest` 的 `incarnation`、`probe` 与 `label`，持久 `Envelope` 的 `handoffs`）。再多就必须换 wire kind，而不是继续加补零。
const MAX_ZERO_TAIL_PADDING: usize = 4;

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
    use super::decode_bounded;

    #[test]
    fn trailing_bytes_are_rejected() {
        let mut wire = postcard::to_stdvec(&(7u32, 9u16)).unwrap();
        assert_eq!(decode_bounded::<(u32, u16)>(&wire), Ok((7, 9)));
        wire.push(0);
        assert_eq!(
            decode_bounded::<(u32, u16)>(&wire),
            Err(postcard::Error::DeserializeBadEncoding)
        );
    }
}
