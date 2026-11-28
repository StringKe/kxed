use bytes::{Buf, Bytes, BytesMut};
use kxed_runtime::fabric::MAX_PAYLOAD;
use std::collections::VecDeque;
use std::io::IoSlice;
use tokio::io::{AsyncWrite, AsyncWriteExt};

#[cfg(test)]
use tokio::io::AsyncReadExt;

pub(crate) const OUTBOUND_BATCH_FRAMES: usize = 32;
const OUTBOUND_BATCH_SEGMENTS: usize = OUTBOUND_BATCH_FRAMES * 2;

pub(crate) struct OutboundTcpFrame {
    header: [u8; 4],
    body: Bytes,
    offset: usize,
}

impl OutboundTcpFrame {
    pub(crate) fn length_prefixed(body: Bytes) -> std::io::Result<Self> {
        validate_payload(body.len(), std::io::ErrorKind::InvalidInput)?;
        Ok(Self {
            header: (body.len() as u32).to_le_bytes(),
            body,
            offset: 0,
        })
    }

    fn remaining(&self) -> usize {
        4 + self.body.len() - self.offset
    }
}

pub(crate) fn decode_frame(buf: &mut BytesMut) -> std::io::Result<Option<Bytes>> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let mut prefix = &buf[..4];
    let payload_len = prefix.get_u32_le() as usize;
    if payload_len > MAX_PAYLOAD {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame payload must be <=65536 bytes",
        ));
    }
    if buf.len() < 4 + payload_len {
        return Ok(None);
    }
    let _ = buf.split_to(4);
    Ok(Some(buf.split_to(payload_len).freeze()))
}

#[cfg(test)]
pub(crate) fn encode_frame(payload: &[u8], destination: &mut BytesMut) -> std::io::Result<()> {
    validate_payload(payload.len(), std::io::ErrorKind::InvalidInput)?;
    destination.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    destination.extend_from_slice(payload);
    Ok(())
}

fn validate_payload(payload_len: usize, kind: std::io::ErrorKind) -> std::io::Result<()> {
    if payload_len <= MAX_PAYLOAD {
        return Ok(());
    }
    Err(std::io::Error::new(
        kind,
        "frame payload must be <=65536 bytes",
    ))
}

pub(crate) async fn write_outbound_batch<W: AsyncWrite + Unpin>(
    stream: &mut W,
    frames: &mut VecDeque<OutboundTcpFrame>,
) -> std::io::Result<()> {
    while !frames.is_empty() {
        let written = {
            let mut slices: [IoSlice<'_>; OUTBOUND_BATCH_SEGMENTS] =
                std::array::from_fn(|_| IoSlice::new(&[]));
            let count = fill_slices(frames, &mut slices);
            stream.write_vectored(&slices[..count]).await?
        };
        if written == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write TCP frame batch",
            ));
        }
        advance_frames(frames, written);
    }
    stream.flush().await
}

fn fill_slices<'a>(
    frames: &'a VecDeque<OutboundTcpFrame>,
    slices: &mut [IoSlice<'a>; OUTBOUND_BATCH_SEGMENTS],
) -> usize {
    let mut count = 0;
    for frame in frames.iter().take(OUTBOUND_BATCH_FRAMES) {
        if frame.offset < 4 {
            slices[count] = IoSlice::new(&frame.header[frame.offset..]);
            count += 1;
            if !frame.body.is_empty() {
                slices[count] = IoSlice::new(&frame.body);
                count += 1;
            }
        } else {
            let body_offset = frame.offset - 4;
            if body_offset < frame.body.len() {
                slices[count] = IoSlice::new(&frame.body[body_offset..]);
                count += 1;
            }
        }
    }
    count
}

fn advance_frames(frames: &mut VecDeque<OutboundTcpFrame>, mut written: usize) {
    while written > 0 {
        let Some(frame) = frames.front_mut() else {
            return;
        };
        let remaining = frame.remaining();
        if written < remaining {
            frame.offset += written;
            return;
        }
        written -= remaining;
        frames.pop_front();
    }
}

#[cfg(test)]
async fn read_frame<R: tokio::io::AsyncRead + Unpin>(
    stream: &mut R,
    buf: &mut BytesMut,
) -> std::io::Result<Bytes> {
    loop {
        if let Some(frame) = decode_frame(buf)? {
            return Ok(frame);
        }
        if stream.read_buf(buf).await? == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "eof",
            ));
        }
    }
}

#[cfg(test)]
async fn write_frame<W: AsyncWrite + Unpin>(stream: &mut W, payload: &[u8]) -> std::io::Result<()> {
    validate_payload(payload.len(), std::io::ErrorKind::InvalidInput)?;
    let mut frames = VecDeque::from([OutboundTcpFrame::length_prefixed(Bytes::copy_from_slice(
        payload,
    ))?]);
    write_outbound_batch(stream, &mut frames).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn empty_frame_round_trips() {
        let (mut writer, mut reader) = tokio::io::duplex(16);
        write_frame(&mut writer, &[]).await.unwrap();
        let mut buffer = BytesMut::new();
        let frame = read_frame(&mut reader, &mut buffer).await.unwrap();
        assert!(frame.is_empty());
    }

    #[test]
    fn decoder_preserves_partial_and_following_frames() {
        let mut frames = BytesMut::new();
        encode_frame(b"first", &mut frames).unwrap();
        encode_frame(b"second", &mut frames).unwrap();
        let tail = frames.split_off(3);
        assert_eq!(decode_frame(&mut frames).unwrap(), None);
        frames.extend_from_slice(&tail);
        assert_eq!(
            decode_frame(&mut frames).unwrap().unwrap().as_ref(),
            b"first"
        );
        assert_eq!(
            decode_frame(&mut frames).unwrap().unwrap().as_ref(),
            b"second"
        );
        assert!(frames.is_empty());
    }

    #[test]
    fn codec_rejects_oversized_payloads() {
        let mut encoded = BytesMut::new();
        let oversized = vec![0_u8; MAX_PAYLOAD + 1];
        assert_eq!(
            encode_frame(&oversized, &mut encoded).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
        encoded.extend_from_slice(&((MAX_PAYLOAD as u32) + 1).to_le_bytes());
        assert_eq!(
            decode_frame(&mut encoded).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
}
