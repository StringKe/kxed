struct BoundedBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl BoundedBuffer {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(limit.min(256)),
            limit,
        }
    }

    fn reusing(mut bytes: Vec<u8>, limit: usize) -> Self {
        bytes.clear();
        Self { bytes, limit }
    }

    fn with_prefix(prefix: &[u8], limit: usize) -> std::result::Result<Self, Reject> {
        if prefix.len() > limit {
            return Err(Reject::TooLarge);
        }
        let mut output = Self::new(limit);
        output.bytes.extend_from_slice(prefix);
        Ok(output)
    }

    fn append(&mut self, bytes: &[u8]) -> bool {
        let Some(required) = self.bytes.len().checked_add(bytes.len()) else {
            return false;
        };
        if required > self.limit {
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

#[doc(hidden)]
pub fn postcard_bytes<T>(value: &T) -> std::result::Result<Bytes, Reject>
where
    T: serde::Serialize + ?Sized,
{
    postcard_bytes_with_limit(value, kxed_fabric::MAX_PAYLOAD)
}

#[doc(hidden)]
pub fn postcard_bytes_prefixed<T>(value: &T, prefix: &[u8]) -> std::result::Result<Bytes, Reject>
where
    T: serde::Serialize + ?Sized,
{
    let buffer = BoundedBuffer::with_prefix(prefix, kxed_fabric::MAX_PAYLOAD)?;
    postcard::serialize_with_flavor::<T, _, Vec<u8>>(value, buffer)
        .map(Bytes::from)
        .map_err(|error| encode_rejection(&error))
}

pub(crate) fn postcard_bytes_with_limit<T>(
    value: &T,
    limit: usize,
) -> std::result::Result<Bytes, Reject>
where
    T: serde::Serialize + ?Sized,
{
    postcard_encode(value, limit).map_err(|error| encode_rejection(&error))
}

/// 保留 postcard 原始错误：调用方需要区分超出帧上限与类型本身无法编码。
pub(crate) fn postcard_encode<T>(
    value: &T,
    limit: usize,
) -> std::result::Result<Bytes, postcard::Error>
where
    T: serde::Serialize + ?Sized,
{
    postcard::serialize_with_flavor::<T, _, Vec<u8>>(value, BoundedBuffer::new(limit))
        .map(Bytes::from)
}

/// 编码进调用方交来的缓冲区，沿用它的容量；上限与错误和 `postcard_encode` 相同。
pub(crate) fn postcard_encode_reusing<T>(
    value: &T,
    buffer: Vec<u8>,
    limit: usize,
) -> std::result::Result<Vec<u8>, postcard::Error>
where
    T: serde::Serialize + ?Sized,
{
    postcard::serialize_with_flavor::<T, _, Vec<u8>>(value, BoundedBuffer::reusing(buffer, limit))
}

/// Event 的编码入口：类型本身无法编码是调用方缺陷，运维只能从这条 warn 看到是哪个 Event。
pub(crate) fn event_postcard_bytes<E: Event>(
    event: &E,
    limit: usize,
) -> std::result::Result<Bytes, Reject> {
    postcard_encode(event, limit).map_err(|error| {
        let reject = encode_rejection(&error);
        if reject == Reject::Encode {
            tracing::warn!(
                category = "codec",
                status = "rejected",
                protocol = "event",
                event_identity = E::IDENTITY,
                event_kind = E::KIND,
                format = "postcard",
                error = %error,
                "event value cannot be encoded"
            );
        }
        reject
    })
}

fn encode_rejection(error: &postcard::Error) -> Reject {
    match error {
        postcard::Error::SerializeBufferFull => Reject::TooLarge,
        _ => Reject::Encode,
    }
}

use crate::{Event, Reject};
use bytes::Bytes;
