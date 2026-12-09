//! 握手之后的加密 record 层：`[u16 LE 密文长度][AES-256-GCM 密文 ‖ 16B tag]`，nonce 是两个方向各自从 0 起的计数器。
//! 接收方只用期望的下一个 nonce 解密，重放、重排、丢失与截断都在 tag 处失败。

use super::cipher::{RecordKey, TAG_LEN};
use bytes::{Buf, Bytes, BytesMut};
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const LEN_PREFIX: usize = 2;
/// Noise 单条消息上限 65535 字节，扣掉 tag。
pub const MAX_RECORD_PLAIN: usize = u16::MAX as usize - TAG_LEN;
const MAX_RECORD: usize = LEN_PREFIX + MAX_RECORD_PLAIN + TAG_LEN;
/// 超大批次过后缓冲退回这个容量，避免一次大帧让每条 session 长期占着数百 KiB。
const RETAINED_BUFFER: usize = 256 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// 明文直接追加到输出缓冲里当前 record 的长度前缀之后，满一条就原地加密并补 tag：每字节只拷一次。
struct Sealer {
    key: RecordKey,
    nonce: u64,
    out: Vec<u8>,
    open: Option<usize>,
}

impl Sealer {
    fn append(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let start = *self.open.get_or_insert_with(|| {
                self.out.extend_from_slice(&[0; LEN_PREFIX]);
                self.out.len() - LEN_PREFIX
            });
            let used = self.out.len() - start - LEN_PREFIX;
            let take = (MAX_RECORD_PLAIN - used).min(bytes.len());
            self.out.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if used + take == MAX_RECORD_PLAIN {
                self.seal()?;
            }
        }
        Ok(())
    }

    fn seal(&mut self) -> io::Result<()> {
        let Some(start) = self.open.take() else {
            return Ok(());
        };
        let tag = self
            .key
            .seal(self.nonce, &mut self.out[start + LEN_PREFIX..])?;
        self.out.extend_from_slice(tag.as_ref());
        let len = (self.out.len() - start - LEN_PREFIX) as u16;
        self.out[start..start + LEN_PREFIX].copy_from_slice(&len.to_le_bytes());
        self.nonce += 1;
        Ok(())
    }
}

/// 将任意字节流切片成加密 record 写出的通用写入器。
pub struct RecordWriter<W> {
    inner: W,
    sealer: Sealer,
}

/// 批量分段写入的临时句柄，由 [`RecordWriter::write_segmented`] 回调提供。
pub struct RecordBatchWriter<'a> {
    sealer: &'a mut Sealer,
}

impl RecordBatchWriter<'_> {
    pub fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sealer.append(bytes)
    }
}

impl<W: AsyncWrite + Unpin> RecordWriter<W> {
    pub fn new(inner: W, key: RecordKey) -> Self {
        Self {
            inner,
            sealer: Sealer {
                key,
                nonce: 0,
                out: Vec::new(),
                open: None,
            },
        }
    }

    /// 连续写入一段明文字节并在一次 `write_all` 中刷出全部密文 record。
    pub async fn write_contiguous(&mut self, bytes: &[u8]) -> io::Result<()> {
        let sealed = self.sealer.append(bytes);
        self.flush(sealed).await
    }

    /// 通过回调向同一批次追加多段明文切片，最后一次 `write_all` 刷出，避免额外拼接拷贝。
    pub async fn write_segmented<F>(&mut self, push: F) -> io::Result<()>
    where
        F: FnOnce(&mut RecordBatchWriter<'_>) -> io::Result<()>,
    {
        let sealed = {
            let mut batch = RecordBatchWriter {
                sealer: &mut self.sealer,
            };
            push(&mut batch)
        };
        self.flush(sealed).await
    }

    /// 写入一条带 `u32` LE 长度前缀的加密帧。
    pub async fn write_length_prefixed(
        &mut self,
        payload: &[u8],
        max_frame_bytes: usize,
    ) -> io::Result<()> {
        if payload.is_empty() || payload.len() > max_frame_bytes {
            return Err(invalid("cluster transport frame length"));
        }
        let len_prefix = (payload.len() as u32).to_le_bytes();
        self.write_segmented(|batch| {
            batch.append(&len_prefix)?;
            batch.append(payload)
        })
        .await
    }

    async fn flush(&mut self, sealed: io::Result<()>) -> io::Result<()> {
        let sealed = sealed.and_then(|()| self.sealer.seal());
        let written = match sealed {
            Ok(()) => self.inner.write_all(&self.sealer.out).await,
            Err(error) => Err(error),
        };
        self.sealer.open = None;
        self.sealer.out.clear();
        if self.sealer.out.capacity() > RETAINED_BUFFER {
            self.sealer.out.shrink_to(RETAINED_BUFFER);
        }
        written
    }
}

/// 把 `plain` 切成 record 追加到 `out`；空明文不产生 record。
#[cfg(any(test, feature = "fuzz"))]
pub fn seal_records(
    key: &RecordKey,
    nonce: &mut u64,
    plain: &[u8],
    out: &mut Vec<u8>,
) -> io::Result<()> {
    let mut sealer = Sealer {
        key: key.clone(),
        nonce: *nonce,
        out: std::mem::take(out),
        open: None,
    };
    let sealed = sealer.append(plain).and_then(|()| sealer.seal());
    *nonce = sealer.nonce;
    *out = sealer.out;
    sealed
}

/// 从底层字节流解密 record 并按需切帧的通用读取器。
pub struct RecordReader<R> {
    inner: R,
    key: RecordKey,
    nonce: u64,
    cipher: BytesMut,
    plain: BytesMut,
}

impl<R: AsyncRead + Unpin> RecordReader<R> {
    pub fn new(inner: R, key: RecordKey) -> Self {
        Self {
            inner,
            key,
            nonce: 0,
            cipher: BytesMut::with_capacity(8 * 1024),
            plain: BytesMut::with_capacity(8 * 1024),
        }
    }

    /// 至少再解出一条 record 的明文。tag 不符说明密文被篡改、重放、重排或丢失，按 `InvalidData` 报出。
    async fn fill(&mut self) -> io::Result<()> {
        loop {
            if self.cipher.len() >= LEN_PREFIX {
                let len = usize::from(u16::from_le_bytes([self.cipher[0], self.cipher[1]]));
                if len < TAG_LEN {
                    return Err(invalid("cluster transport record length"));
                }
                if self.cipher.len() >= LEN_PREFIX + len {
                    return self.open(len);
                }
            }
            self.cipher.reserve(MAX_RECORD);
            if self.inner.read_buf(&mut self.cipher).await? == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "cluster transport eof",
                ));
            }
        }
    }

    /// 明文缓冲为空时从密文缓冲切出当前 record 原地解密并直接作为明文切片；
    /// 已有半帧明文时追加到末尾。解密失败不推进 nonce，通道随即关闭。
    fn open(&mut self, len: usize) -> io::Result<()> {
        let record = &mut self.cipher[LEN_PREFIX..LEN_PREFIX + len];
        let plain = self.key.open(self.nonce, record)?;
        if self.plain.is_empty() {
            let plain_len = plain.len();
            let mut opened = self.cipher.split_to(LEN_PREFIX + len);
            opened.advance(LEN_PREFIX);
            opened.truncate(plain_len);
            self.plain = opened;
        } else {
            self.plain.extend_from_slice(plain);
            self.cipher.advance(LEN_PREFIX + len);
        }
        self.nonce += 1;
        Ok(())
    }

    #[cfg(all(test, feature = "fabric"))]
    pub(crate) fn nonce(&self) -> u64 {
        self.nonce
    }

    pub async fn read_exact(&mut self, count: usize) -> io::Result<Bytes> {
        while self.plain.len() < count {
            self.fill().await?;
        }
        Ok(self.plain.split_to(count).freeze())
    }

    /// 明文为 `u32` LE 长度前缀帧流，切帧与加密 record 边界无关。
    pub async fn read_length_prefixed(&mut self, max_frame_bytes: usize) -> io::Result<Bytes> {
        loop {
            if self.plain.len() >= 4 {
                let mut prefix = &self.plain[..4];
                let length = prefix.get_u32_le() as usize;
                if length == 0 || length > max_frame_bytes {
                    return Err(invalid("cluster transport frame length"));
                }
                if self.plain.len() >= 4 + length {
                    self.plain.advance(4);
                    return Ok(self.plain.split_to(length).freeze());
                }
            }
            self.fill().await?;
        }
    }
}
