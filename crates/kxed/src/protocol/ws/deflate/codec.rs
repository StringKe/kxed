//! RFC 7692 raw deflate/inflate 与 RFC 6455 帧编解码。

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use tokio::io::{AsyncRead, AsyncReadExt};
use tungstenite::error::{CapacityError, ProtocolError};

/// 小于该字节数的帧（如 ack、小控制响应）跳过 deflate，避免压缩膨胀与无谓 CPU 开销。
pub(crate) const MIN_COMPRESS_BYTES: usize = 128;
const SYNC_FLUSH_TAIL: [u8; 4] = [0x00, 0x00, 0xff, 0xff];

pub(crate) const OP_CONT: u8 = 0x0;
pub(crate) const OP_TEXT: u8 = 0x1;
pub(crate) const OP_BINARY: u8 = 0x2;
pub(crate) const OP_CLOSE: u8 = 0x8;
pub(crate) const OP_PING: u8 = 0x9;
pub(crate) const OP_PONG: u8 = 0xA;

pub(crate) struct RawFrame {
    pub(crate) fin: bool,
    pub(crate) rsv1: bool,
    pub(crate) opcode: u8,
    pub(crate) payload: Vec<u8>,
}

/// RFC 7692 Section 7.2.1：raw deflate + Sync Flush，剥离末尾 `0x00 0x00 0xff 0xff`。
/// 返回 `Some(compressed)` 表示压缩有效；返回 `None` 时调用方发未压缩帧（`RSV1 = 0`）。
pub(crate) fn compress_payload(input: &[u8]) -> Option<Vec<u8>> {
    if input.len() < MIN_COMPRESS_BYTES {
        return None;
    }
    let mut compressor = Compress::new(Compression::fast(), false);
    let mut output = Vec::with_capacity((input.len() / 2).max(64));
    let mut offset = 0usize;
    let mut buf = [0u8; 4096];
    while offset < input.len() {
        let before_in = compressor.total_in();
        let before_out = compressor.total_out();
        compressor
            .compress(&input[offset..], &mut buf, FlushCompress::None)
            .ok()?;
        let consumed = (compressor.total_in() - before_in) as usize;
        let produced = (compressor.total_out() - before_out) as usize;
        offset += consumed;
        output.extend_from_slice(&buf[..produced]);
        if consumed == 0 && produced == 0 {
            return None;
        }
    }
    loop {
        let before_out = compressor.total_out();
        let status = compressor
            .compress(&[], &mut buf, FlushCompress::Sync)
            .ok()?;
        let produced = (compressor.total_out() - before_out) as usize;
        output.extend_from_slice(&buf[..produced]);
        if produced < buf.len() && matches!(status, Status::Ok | Status::StreamEnd) {
            break;
        }
    }
    if !output.ends_with(&SYNC_FLUSH_TAIL) {
        return None;
    }
    output.truncate(output.len() - SYNC_FLUSH_TAIL.len());
    (output.len() < input.len()).then_some(output)
}

/// RFC 7692 Section 7.2.2：补回 `0x00 0x00 0xff 0xff` 后 raw inflate，严格校验解压上限防 zip bomb。
pub(crate) fn decompress_payload(
    compressed: &[u8],
    max_payload: usize,
) -> Result<Vec<u8>, tungstenite::Error> {
    let mut input = Vec::with_capacity(compressed.len() + SYNC_FLUSH_TAIL.len());
    input.extend_from_slice(compressed);
    input.extend_from_slice(&SYNC_FLUSH_TAIL);

    let mut decompressor = Decompress::new(false);
    let mut output = Vec::with_capacity((compressed.len() * 2).min(max_payload).max(64));
    let mut offset = 0usize;
    let mut buf = [0u8; 4096];
    loop {
        let before_in = decompressor.total_in();
        let before_out = decompressor.total_out();
        let status = decompressor
            .decompress(&input[offset..], &mut buf, FlushDecompress::Sync)
            .map_err(|_| tungstenite::Error::Protocol(ProtocolError::InvalidOpcode(0)))?;
        let consumed = (decompressor.total_in() - before_in) as usize;
        let produced = (decompressor.total_out() - before_out) as usize;
        offset += consumed;
        if output.len().saturating_add(produced) > max_payload {
            return Err(tungstenite::Error::Capacity(
                CapacityError::MessageTooLong {
                    size: output.len().saturating_add(produced),
                    max_size: max_payload,
                },
            ));
        }
        output.extend_from_slice(&buf[..produced]);
        if status == Status::StreamEnd || (offset >= input.len() && produced == 0) {
            break;
        }
        if consumed == 0 && produced == 0 {
            break;
        }
    }
    Ok(output)
}

/// 编码服务端出站帧（RFC 6455 服务端帧不加 mask）。
pub(crate) fn encode_server_frame(fin: bool, rsv1: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + payload.len());
    let mut b0 = opcode & 0x0f;
    if fin {
        b0 |= 0x80;
    }
    if rsv1 {
        b0 |= 0x40;
    }
    out.push(b0);
    let len = payload.len();
    if len <= 125 {
        out.push(len as u8);
    } else if len <= 65535 {
        out.push(126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

/// 读取客户端入站帧：强制校验 mask、保留位与帧长度上限。
pub(crate) async fn read_client_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_frame_size: usize,
) -> Result<Option<RawFrame>, tungstenite::Error> {
    let mut head = [0u8; 2];
    match reader.read_exact(&mut head).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(tungstenite::Error::Io(err)),
    }
    let fin = (head[0] & 0x80) != 0;
    let rsv1 = (head[0] & 0x40) != 0;
    let rsv23 = (head[0] & 0x30) != 0;
    let opcode = head[0] & 0x0f;
    if rsv23 {
        return Err(tungstenite::Error::Protocol(
            ProtocolError::NonZeroReservedBits,
        ));
    }
    let masked = (head[1] & 0x80) != 0;
    if !masked {
        return Err(tungstenite::Error::Protocol(
            ProtocolError::UnmaskedFrameFromClient,
        ));
    }
    let len_code = head[1] & 0x7f;
    let payload_len: usize = match len_code {
        0..=125 => len_code as usize,
        126 => {
            let mut ext = [0u8; 2];
            reader
                .read_exact(&mut ext)
                .await
                .map_err(tungstenite::Error::Io)?;
            u16::from_be_bytes(ext) as usize
        }
        _ => {
            let mut ext = [0u8; 8];
            reader
                .read_exact(&mut ext)
                .await
                .map_err(tungstenite::Error::Io)?;
            let len = u64::from_be_bytes(ext);
            usize::try_from(len).map_err(|_| {
                tungstenite::Error::Capacity(CapacityError::MessageTooLong {
                    size: usize::MAX,
                    max_size: max_frame_size,
                })
            })?
        }
    };
    let is_control = (opcode & 0x08) != 0;
    if is_control {
        if !fin {
            return Err(tungstenite::Error::Protocol(
                ProtocolError::FragmentedControlFrame,
            ));
        }
        if rsv1 {
            return Err(tungstenite::Error::Protocol(
                ProtocolError::NonZeroReservedBits,
            ));
        }
        if payload_len > 125 {
            return Err(tungstenite::Error::Protocol(
                ProtocolError::ControlFrameTooBig,
            ));
        }
    } else if payload_len > max_frame_size {
        return Err(tungstenite::Error::Capacity(
            CapacityError::MessageTooLong {
                size: payload_len,
                max_size: max_frame_size,
            },
        ));
    }
    let mut mask = [0u8; 4];
    reader
        .read_exact(&mut mask)
        .await
        .map_err(tungstenite::Error::Io)?;
    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        reader
            .read_exact(&mut payload)
            .await
            .map_err(tungstenite::Error::Io)?;
        apply_mask(&mut payload, mask);
    }
    Ok(Some(RawFrame {
        fin,
        rsv1,
        opcode,
        payload,
    }))
}

pub(crate) fn apply_mask(buf: &mut [u8], mask: [u8; 4]) {
    for (i, byte) in buf.iter_mut().enumerate() {
        *byte ^= mask[i & 3];
    }
}
