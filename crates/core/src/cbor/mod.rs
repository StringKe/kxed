//! 业务载荷的 CBOR 编解码。常见形状直接写读字节，输出与 ciborium 逐字节相同；
//! tag、不定长与一切解码失败回落到 ciborium，接受与拒绝的结论因此只由它给出。

mod de;
mod prescan;
mod ser;
#[cfg(test)]
mod tests;

pub use prescan::has_indefinite_bignum;
use serde::de::DeserializeOwned;
use serde::Serialize;

/// 编码失败：超出上限是调用方可预期的容量结果，`Invalid` 是类型本身无法编码，带编码器原文供日志使用。
#[derive(Debug, PartialEq, Eq)]
pub enum EncodeFailure {
    TooLarge,
    Invalid(String),
}

/// 编码进调用方交来的缓冲区（先清空，沿用它的容量），长度不超过 `limit`。
pub fn encode_into<T: Serialize + ?Sized>(
    value: &T,
    mut buffer: Vec<u8>,
    limit: usize,
) -> Result<Vec<u8>, EncodeFailure> {
    buffer.clear();
    match ser::encode(value, &mut buffer, limit) {
        Ok(()) => Ok(buffer),
        Err(ser::Failure::TooLarge) => Err(EncodeFailure::TooLarge),
        Err(ser::Failure::Invalid(message)) => Err(EncodeFailure::Invalid(message)),
        Err(ser::Failure::Unsupported) => {
            buffer.clear();
            reference_encode(value, buffer, limit)
        }
    }
}

/// 尾随字节按解码失败处理：一帧只能携带一个值。
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    de::decode(bytes).or_else(|| reference_decode(bytes))
}

/// 限长写入器：超过上限立即失败，用来区分「超限」与「类型无法编码」。
struct Limited {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl std::io::Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(std::io::Error::other(
                "encoded value exceeds its wire limit",
            ));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn reference_encode<T: Serialize + ?Sized>(
    value: &T,
    bytes: Vec<u8>,
    limit: usize,
) -> Result<Vec<u8>, EncodeFailure> {
    let mut output = Limited {
        bytes,
        limit,
        exceeded: false,
    };
    match ciborium::ser::into_writer(value, &mut output) {
        Ok(()) => Ok(output.bytes),
        Err(_) if output.exceeded => Err(EncodeFailure::TooLarge),
        Err(error) => Err(EncodeFailure::Invalid(error.to_string())),
    }
}

fn reference_decode<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    if has_indefinite_bignum(bytes) || prescan::has_impossible_container(bytes) {
        return None;
    }
    let mut rest = bytes;
    let value =
        with_scratch(|scratch| ciborium::de::from_reader_with_buffer(&mut rest, scratch)).ok()?;
    rest.is_empty().then_some(value)
}

/// `ciborium::de::from_reader` 每次解码都清零一块 4KiB 栈缓冲；线程内复用同样大小的一块，规则不变。嵌套解码拿不到这块时各自分配。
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
