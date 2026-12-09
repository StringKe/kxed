//! 带定长字节上限的 postcard 序列化缓冲，底层复用 `kxed_utils::codec::BoundedBuffer`。

use bytes::Bytes;
use kxed_utils::codec::BoundedBuffer;
use postcard::ser_flavors::Flavor;

pub struct CappedBytes(BoundedBuffer);

impl CappedBytes {
    pub fn new(limit: usize) -> Self {
        Self(BoundedBuffer::new(limit))
    }

    pub fn with_prefix(prefix: &[u8], limit: usize) -> Option<Self> {
        BoundedBuffer::with_prefix(prefix, limit).map(Self)
    }
}

impl Flavor for CappedBytes {
    type Output = Bytes;

    fn try_push(&mut self, data: u8) -> postcard::Result<()> {
        self.0
            .push(data)
            .then_some(())
            .ok_or(postcard::Error::SerializeBufferFull)
    }

    fn try_extend(&mut self, data: &[u8]) -> postcard::Result<()> {
        self.0
            .append(data)
            .then_some(())
            .ok_or(postcard::Error::SerializeBufferFull)
    }

    fn finalize(self) -> postcard::Result<Self::Output> {
        Ok(Bytes::from(self.0.into_vec()))
    }
}
