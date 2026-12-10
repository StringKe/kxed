//! 限长序列化缓冲与只计长度的限长写入器：超出上限立即失败，不预先分配完整缓冲。

use std::io;

/// 限长写入器：超过 `limit` 立即失败并记录超限标记，按需翻倍扩容且绝不超过 `limit`。
#[derive(Debug)]
pub struct BoundedBuffer {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl BoundedBuffer {
    /// 创建上限为 `limit` 字节的新缓冲。
    pub fn new(limit: usize) -> Self {
        Self::reusing(Vec::with_capacity(limit.min(256)), limit)
    }

    /// 复用已有 `Vec<u8>` 的容量（先清空）创建限长缓冲。
    pub fn reusing(mut bytes: Vec<u8>, limit: usize) -> Self {
        bytes.clear();
        Self {
            bytes,
            limit,
            exceeded: false,
        }
    }

    /// 以 `prefix` 初始化限长缓冲；若 `prefix.len() > limit` 返回 `None`。
    pub fn with_prefix(prefix: &[u8], limit: usize) -> Option<Self> {
        if prefix.len() > limit {
            return None;
        }
        let mut output = Self::new(limit);
        output.bytes.extend_from_slice(prefix);
        Some(output)
    }

    /// 追加单个字节；超限时置位 `exceeded` 并返回 `false`。
    pub fn push(&mut self, byte: u8) -> bool {
        self.append(&[byte])
    }

    /// 追加字节切片；超限时置位 `exceeded` 并返回 `false`。
    pub fn append(&mut self, bytes: &[u8]) -> bool {
        let Some(required) = self
            .bytes
            .len()
            .checked_add(bytes.len())
            .filter(|required| *required <= self.limit)
        else {
            self.exceeded = true;
            return false;
        };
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

    /// 写入过程是否曾触发上限。
    pub fn is_exceeded(&self) -> bool {
        self.exceeded
    }

    /// 取出已写入的字节。
    pub fn into_vec(self) -> Vec<u8> {
        self.bytes
    }
}

impl io::Write for BoundedBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.append(bytes)
            .then_some(bytes.len())
            .ok_or_else(|| io::Error::other("encoded value exceeds its wire limit"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 只计长度、不保留字节的限长写入器：用于前置容量判定而避免分配与拷贝。
#[derive(Clone, Copy, Debug)]
pub struct LengthCounter {
    written: usize,
    limit: usize,
}

impl LengthCounter {
    /// 创建上限为 `limit` 字节的计数器。
    pub const fn new(limit: usize) -> Self {
        Self { written: 0, limit }
    }

    /// 已累计的字节数。
    pub const fn written(&self) -> usize {
        self.written
    }
}

impl io::Write for LengthCounter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let limit = self.limit;
        self.written = self
            .written
            .checked_add(bytes.len())
            .filter(|written| *written <= limit)
            .ok_or_else(|| io::Error::other("encoded value exceeds its wire limit"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{BoundedBuffer, LengthCounter};
    use std::io::Write;

    #[test]
    fn bounded_buffer_stops_at_limit_and_flags_exceeded() {
        let mut buf = BoundedBuffer::with_prefix(b"ab", 5).expect("prefix fits");
        assert!(buf.write_all(b"cde").is_ok());
        assert!(!buf.is_exceeded());
        assert!(buf.write_all(b"f").is_err());
        assert!(buf.is_exceeded());
        assert_eq!(buf.into_vec(), b"abcde");
    }

    #[test]
    fn length_counter_tracks_written_up_to_limit() {
        let mut counter = LengthCounter::new(4);
        assert!(counter.write_all(b"ab").is_ok());
        assert!(counter.write_all(b"cd").is_ok());
        assert_eq!(counter.written(), 4);
        assert!(counter.write_all(b"e").is_err());
    }
}
