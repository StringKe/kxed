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

pub(crate) fn decode_bounded<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, postcard::Error> {
    postcard::from_bytes(bytes)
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
