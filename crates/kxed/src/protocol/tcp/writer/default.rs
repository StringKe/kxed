use super::{bounded_write, next_frame, Idle};
use crate::outbound::{BytePermits, ClientFrameReceiver, QueuedClientFrame};
use crate::protocol::tcp::codec;
use crate::AppErr;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;

pub(super) async fn default_tcp_writer<W: AsyncWrite + Unpin>(
    mut write: W,
    mut receiver: ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
    failed: impl Fn(&W) -> bool,
) -> std::result::Result<(), AppErr> {
    let mut frames = std::collections::VecDeque::with_capacity(codec::OUTBOUND_BATCH_FRAMES);
    let mut permits = Vec::with_capacity(codec::OUTBOUND_BATCH_FRAMES);
    loop {
        let frame = match next_frame(&mut receiver, &mut termination, &write, &failed).await {
            Idle::Frame(frame) => frame,
            Idle::Closed => break,
            Idle::Departed => return Ok(()),
        };
        queue_default_frame(frame, &mut frames, &mut permits)?;
        while frames.len() < codec::OUTBOUND_BATCH_FRAMES {
            let Some(frame) = receiver.try_recv_ready() else {
                break;
            };
            queue_default_frame(frame, &mut frames, &mut permits)?;
        }
        bounded_write(codec::write_outbound_batch(&mut write, &mut frames)).await?;
        permits.clear();
    }
    bounded_write(write.shutdown()).await?;
    Ok(())
}

fn queue_default_frame(
    queued: QueuedClientFrame,
    frames: &mut std::collections::VecDeque<codec::OutboundTcpFrame>,
    permits: &mut Vec<BytePermits>,
) -> std::result::Result<(), AppErr> {
    let (frame, frame_permits) = queued.into_parts();
    let bytes = frame.into_binary_payload()?;
    frames.push_back(codec::OutboundTcpFrame::length_prefixed(bytes)?);
    permits.push(frame_permits);
    Ok(())
}
