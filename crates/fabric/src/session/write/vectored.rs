use super::FrameSet;
use crate::codec::WIRE_SEGMENTS;
use crate::types::BATCH_FRAMES;
use std::io::IoSlice;
use tokio::io::{AsyncWrite, AsyncWriteExt};

const MAX_WRITE_SLICES: usize = BATCH_FRAMES * WIRE_SEGMENTS;

#[derive(Clone, Copy, Default)]
struct WriteCursor {
    frame: usize,
    segment: usize,
    offset: usize,
}

pub(super) async fn write_frame_set_all<W: AsyncWrite + Unpin, F: FrameSet + ?Sized>(
    writer: &mut W,
    frames: &F,
) -> std::io::Result<()> {
    let mut cursor = WriteCursor::default();
    normalize_cursor(frames, &mut cursor);
    while cursor.frame < frames.frame_count() {
        let mut slices: [IoSlice<'_>; MAX_WRITE_SLICES] =
            std::array::from_fn(|_| IoSlice::new(&[]));
        let count = fill_slices(frames, cursor, &mut slices);
        debug_assert!(count > 0);
        let written = writer.write_vectored(&slices[..count]).await?;
        if written == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "session write returned zero",
            ));
        }
        advance_cursor(frames, &mut cursor, written);
    }
    Ok(())
}

fn fill_slices<'a, F: FrameSet + ?Sized>(
    frames: &'a F,
    cursor: WriteCursor,
    slices: &mut [IoSlice<'a>; MAX_WRITE_SLICES],
) -> usize {
    let mut count = 0;
    let mut frame_index = cursor.frame;
    let mut segment_index = cursor.segment;
    while frame_index < frames.frame_count() && count < slices.len() {
        let frame = frames.frame(frame_index);
        while segment_index < WIRE_SEGMENTS && count < slices.len() {
            let segment = frame.segment(segment_index);
            let offset = if frame_index == cursor.frame && segment_index == cursor.segment {
                cursor.offset
            } else {
                0
            };
            if offset < segment.len() {
                slices[count] = IoSlice::new(&segment[offset..]);
                count += 1;
            }
            segment_index += 1;
        }
        frame_index += 1;
        segment_index = 0;
    }
    count
}

fn advance_cursor<F: FrameSet + ?Sized>(frames: &F, cursor: &mut WriteCursor, mut written: usize) {
    while written > 0 && cursor.frame < frames.frame_count() {
        let segment = frames.frame(cursor.frame).segment(cursor.segment);
        let available = segment.len() - cursor.offset;
        if written < available {
            cursor.offset += written;
            return;
        }
        written -= available;
        cursor.segment += 1;
        cursor.offset = 0;
        normalize_cursor(frames, cursor);
    }
}

fn normalize_cursor<F: FrameSet + ?Sized>(frames: &F, cursor: &mut WriteCursor) {
    while cursor.frame < frames.frame_count() {
        while cursor.segment < WIRE_SEGMENTS {
            if cursor.offset < frames.frame(cursor.frame).segment(cursor.segment).len() {
                return;
            }
            cursor.segment += 1;
            cursor.offset = 0;
        }
        cursor.frame += 1;
        cursor.segment = 0;
    }
}
