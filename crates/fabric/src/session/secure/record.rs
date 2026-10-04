//! 握手之后的加密 record 层：`[u16 LE 密文长度][AES-256-GCM 密文 ‖ 16B tag]`，nonce 是两个方向
//! 各自从 0 起的计数器。接收方只用期望的下一个 nonce 解密，重放、重排、丢失与截断都在 tag 处失败。

use crate::codec::{WireFrame, MAX_FRAME_REST, WIRE_SEGMENTS};
use crate::session::write::FrameSet;
use bytes::{Buf, Bytes, BytesMut};
use snow::StatelessTransportState;
use std::io;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const TAG_LEN: usize = 16;
const LEN_PREFIX: usize = 2;
/// Noise 单条消息上限 65535 字节，扣掉 tag。
pub(crate) const MAX_RECORD_PLAIN: usize = u16::MAX as usize - TAG_LEN;
/// 超大批次过后缓冲退回这个容量，避免一次大帧让每条 session 长期占着数百 KiB。
const RETAINED_BUFFER: usize = 256 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(crate) struct RecordWriter<W> {
    inner: W,
    transport: Arc<StatelessTransportState>,
    nonce: u64,
    plain: Vec<u8>,
    cipher: Vec<u8>,
}

impl<W: AsyncWrite + Unpin> RecordWriter<W> {
    pub(crate) fn new(inner: W, transport: Arc<StatelessTransportState>) -> Self {
        Self {
            inner,
            transport,
            nonce: 0,
            plain: Vec::new(),
            cipher: Vec::new(),
        }
    }

    /// 一批帧拼进同一段明文，按 record 上限切开逐条加密，最后一次 `write_all`。
    pub(crate) async fn write_frames<F: FrameSet + ?Sized>(
        &mut self,
        frames: &F,
    ) -> io::Result<()> {
        for index in 0..frames.frame_count() {
            let frame: &WireFrame = frames.frame(index);
            for segment in 0..WIRE_SEGMENTS {
                self.plain.extend_from_slice(frame.segment(segment));
            }
        }
        self.flush().await
    }

    pub(crate) async fn write_contiguous(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.plain.extend_from_slice(bytes);
        self.flush().await
    }

    async fn flush(&mut self) -> io::Result<()> {
        self.cipher.clear();
        let sealed = seal_records(
            &self.transport,
            &mut self.nonce,
            &self.plain,
            &mut self.cipher,
        );
        self.plain.clear();
        sealed?;
        let written = self.inner.write_all(&self.cipher).await;
        for buffer in [&mut self.plain, &mut self.cipher] {
            if buffer.capacity() > RETAINED_BUFFER {
                buffer.shrink_to(RETAINED_BUFFER);
            }
        }
        written
    }
}

/// 把 `plain` 切成 record 追加到 `out`；空明文不产生 record。
pub(crate) fn seal_records(
    transport: &StatelessTransportState,
    nonce: &mut u64,
    plain: &[u8],
    out: &mut Vec<u8>,
) -> io::Result<()> {
    for chunk in plain.chunks(MAX_RECORD_PLAIN) {
        if *nonce == u64::MAX {
            return Err(io::Error::other("fabric record nonce exhausted"));
        }
        let start = out.len();
        out.resize(start + LEN_PREFIX + chunk.len() + TAG_LEN, 0);
        let len = transport
            .write_message(*nonce, chunk, &mut out[start + LEN_PREFIX..])
            .map_err(io::Error::other)?;
        out[start..start + LEN_PREFIX].copy_from_slice(&(len as u16).to_le_bytes());
        out.truncate(start + LEN_PREFIX + len);
        *nonce += 1;
    }
    Ok(())
}

pub(crate) struct RecordReader<R> {
    inner: R,
    transport: Arc<StatelessTransportState>,
    nonce: u64,
    cipher: BytesMut,
    plain: BytesMut,
}

impl<R: AsyncRead + Unpin> RecordReader<R> {
    pub(crate) fn new(inner: R, transport: Arc<StatelessTransportState>) -> Self {
        Self {
            inner,
            transport,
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
                    return Err(invalid("fabric record length"));
                }
                if self.cipher.len() >= LEN_PREFIX + len {
                    return self.open(len);
                }
                self.cipher.reserve(LEN_PREFIX + len - self.cipher.len());
            } else {
                self.cipher.reserve(4096);
            }
            if self.inner.read_buf(&mut self.cipher).await? == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "fabric session eof",
                ));
            }
        }
    }

    fn open(&mut self, len: usize) -> io::Result<()> {
        let start = self.plain.len();
        self.plain.resize(start + len, 0);
        let record = &self.cipher[LEN_PREFIX..LEN_PREFIX + len];
        let opened = self
            .transport
            .read_message(self.nonce, record, &mut self.plain[start..]);
        let Ok(count) = opened else {
            self.plain.truncate(start);
            return Err(invalid("fabric record authentication failed"));
        };
        self.plain.truncate(start + count);
        self.cipher.advance(LEN_PREFIX + len);
        self.nonce += 1;
        Ok(())
    }

    pub(crate) async fn read_exact(&mut self, count: usize) -> io::Result<Bytes> {
        while self.plain.len() < count {
            self.fill().await?;
        }
        Ok(self.plain.split_to(count).freeze())
    }

    /// 明文是原来的 u32 LE length-prefix 帧流，切帧与 record 边界无关。
    pub(crate) async fn read_frame(&mut self) -> io::Result<Bytes> {
        loop {
            if self.plain.len() >= 4 {
                let mut prefix = &self.plain[..4];
                let length = prefix.get_u32_le() as usize;
                if length == 0 || length > MAX_FRAME_REST {
                    return Err(invalid("fabric frame length"));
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
