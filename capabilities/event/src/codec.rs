use crate::{Bytes, Event, EventJsonError, Reject};
use serde::Serialize;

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

pub fn postcard_bytes<T>(value: &T) -> Result<Bytes, Reject>
where
    T: Serialize + ?Sized,
{
    postcard_encode(value).map_err(|error| encode_rejection(&error))
}

/// Event 的编码入口：类型本身无法编码是调用方缺陷，运维只能从这条 warn 看到是哪个 Event。
pub(crate) fn event_postcard_bytes<E: Event>(event: &E) -> Result<Bytes, Reject> {
    postcard_encode(event).map_err(|error| {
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

fn postcard_encode<T>(value: &T) -> Result<Bytes, postcard::Error>
where
    T: Serialize + ?Sized,
{
    postcard::serialize_with_flavor::<T, _, Vec<u8>>(
        value,
        BoundedBuffer::new(kxed_fabric::MAX_PAYLOAD),
    )
    .map(Bytes::from)
}

fn encode_rejection(error: &postcard::Error) -> Reject {
    match error {
        postcard::Error::SerializeBufferFull => Reject::TooLarge,
        _ => Reject::Encode,
    }
}

/// 输入必须恰好用尽：对端在末尾追加字段时，`from_bytes` 会静默丢掉多出的字节，
/// 旧进程按旧形状继续执行而不是拒绝这条形状不符的帧。
pub fn postcard_from<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    match postcard::take_from_bytes(bytes) {
        Ok((value, [])) => Some(value),
        _ => None,
    }
}

pub fn event_json_result<E: Serialize>(kind: &str, event: &E) -> Result<Bytes, EventJsonError> {
    #[derive(Serialize)]
    struct EventEnvelope<'a, T> {
        kind: &'a str,
        body: &'a T,
    }

    let mut output = BoundedBuffer::new(kxed_fabric::MAX_PAYLOAD);
    match serde_json::to_writer(&mut output, &EventEnvelope { kind, body: event }) {
        Ok(()) => Ok(output.finish()),
        Err(_) if output.exceeded => Err(EventJsonError::TooLarge),
        Err(error) => {
            tracing::warn!(
                category = "codec",
                status = "rejected",
                protocol = "event",
                event_kind = kind,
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
    use super::postcard_from;

    #[test]
    fn postcard_from_rejects_trailing_bytes() {
        assert_eq!(postcard_from::<u32>(&[1]), Some(1));
        assert_eq!(postcard_from::<u32>(&[1, 0]), None);
        assert_eq!(postcard_from::<(u32, u32)>(&[1]), None);
    }
}
