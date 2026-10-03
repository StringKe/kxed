mod vectored;

use super::{CloseReason, QueuedAck, QueuedReply, Session, CREDIT_FLUSH};
use crate::budget::Budgeted;
use crate::codec::{encode, Frame, WireFrame};
use crate::types::{ACK_BATCH_IDS, BATCH_BYTES, BATCH_FRAMES, CTRL_Q};
use bytes::Bytes;
use flume::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use vectored::write_frame_set_all;

pub(super) struct WriteBatch {
    controls: Vec<WireFrame>,
    replies: Vec<WireFrame>,
    applications: Vec<WireFrame>,
    bytes: usize,
    coalesced_frames: usize,
}

impl WriteBatch {
    pub(super) fn new() -> Self {
        Self {
            controls: Vec::new(),
            replies: Vec::new(),
            applications: Vec::with_capacity(BATCH_FRAMES),
            bytes: 0,
            coalesced_frames: 0,
        }
    }

    fn push_control(&mut self, frame: Bytes) {
        self.bytes += frame.len();
        self.controls.push(WireFrame::contiguous(frame));
    }

    fn push_reply(&mut self, frame: WireFrame) {
        self.bytes += frame.len();
        self.replies.push(frame);
    }

    pub(super) fn push_app(&mut self, frame: WireFrame) {
        self.bytes += frame.len();
        self.applications.push(frame);
    }

    fn frame_count(&self) -> usize {
        self.controls.len() + self.replies.len() + self.applications.len()
    }

    fn frame(&self, index: usize) -> &WireFrame {
        if index < self.controls.len() {
            return &self.controls[index];
        }
        let index = index - self.controls.len();
        if index < self.replies.len() {
            return &self.replies[index];
        }
        &self.applications[index - self.replies.len()]
    }

    fn is_empty(&self) -> bool {
        self.frame_count() == 0
    }

    fn is_full(&self) -> bool {
        self.frame_count() >= BATCH_FRAMES || self.bytes >= BATCH_BYTES
    }

    fn clear(&mut self) {
        self.controls.clear();
        self.replies.clear();
        self.applications.clear();
        self.bytes = 0;
        self.coalesced_frames = 0;
    }

    fn should_coalesce(&self) -> bool {
        self.frame_count() > self.coalesced_frames
            && !self.is_full()
            && self.controls.is_empty()
            && self.replies.is_empty()
            && self.applications.iter().all(|frame| !frame.is_ask())
    }
}

pub(super) async fn writer<W: AsyncWrite + Unpin>(
    session: Arc<Session>,
    mut writer: W,
    app_rx: Receiver<Budgeted<WireFrame>>,
    reply_rx: Receiver<QueuedReply>,
    ack_rx: Receiver<QueuedAck>,
    cancel_rx: Receiver<u128>,
) {
    let mut batch = WriteBatch::new();
    let mut timer = Box::pin(tokio::time::sleep(CREDIT_FLUSH));
    loop {
        // Notified 在构造时就锁定 notify_waiters 代数，必须早于任何 closed 与队列读取；
        // 否则 close_queues 的三次 notify_waiters 会整体落进读取与构造之间被丢掉，
        // writer 永久停在无 timer 的 select 上，retire_session 的清理随之挂死。
        let mut credit_wake = std::pin::pin!(session.credit_return.wake().notified());
        let mut control_wake = std::pin::pin!(session.control_notify.notified());
        let mut close_wake = std::pin::pin!(session.close_notify.notified());
        if drain_cancels(&mut batch, &cancel_rx) {
            if let Err(error) = write_batch_all(&mut writer, &batch).await {
                return write_failed(&session, &error);
            }
            batch.clear();
            continue;
        }
        if let Some(count) = session.take_due_credit() {
            if let Err(error) = writer.write_all(&encode(&Frame::Credit(count))).await {
                return write_failed(&session, &error);
            }
            continue;
        }
        // 必须早于 outbound_drained：session 已关闭时这一轮就是最后一轮，
        // 排在后面的 Departing 永远写不出去，对端只剩 EOF 可看。
        if session.take_pending_departure() {
            let written = writer.write_all(&encode(&Frame::Departing)).await;
            session.finish_departure();
            if let Err(error) = written {
                return write_failed(&session, &error);
            }
            continue;
        }
        drain_priority(&mut batch, &app_rx, &reply_rx, &ack_rx);
        if outbound_drained(&session, &batch, &app_rx, &reply_rx, &ack_rx, &cancel_rx) {
            return;
        }
        if !batch.is_empty() {
            if batch.should_coalesce() {
                // 只有上一轮让出后增加了帧才继续合批；无新增立即写出，最多由帧数上限约束。
                batch.coalesced_frames = batch.frame_count();
                tokio::task::yield_now().await;
                continue;
            }
            if let Err(error) = write_batch_all(&mut writer, &batch).await {
                return write_failed(&session, &error);
            }
            batch.clear();
            continue;
        }

        let deadline = credit_wait(&session).map(|wait| tokio::time::Instant::now() + wait);
        if let Some(deadline) = deadline {
            timer.as_mut().reset(deadline);
            tokio::select! {
                _ = credit_wake.as_mut() => {}
                _ = control_wake.as_mut() => {}
                _ = close_wake.as_mut() => {}
                _ = timer.as_mut() => {}
            }
        } else {
            tokio::select! {
                _ = credit_wake.as_mut() => {}
                _ = control_wake.as_mut() => {}
                _ = close_wake.as_mut() => {}
            }
        }
    }
}

/// close 会 abort reader，写失败的原因只能在这里留下。
fn write_failed(session: &Session, error: &std::io::Error) {
    tracing::debug!(peer = %session.peer, error = %error, "fabric session write failed");
    session.close(CloseReason::WriteError);
}

fn outbound_drained(
    session: &Session,
    batch: &WriteBatch,
    app_rx: &Receiver<Budgeted<WireFrame>>,
    reply_rx: &Receiver<QueuedReply>,
    ack_rx: &Receiver<QueuedAck>,
    cancel_rx: &Receiver<u128>,
) -> bool {
    session.is_closed()
        && batch.is_empty()
        && session.credit_return.pending() == 0
        && app_rx.is_disconnected()
        && app_rx.is_empty()
        && reply_rx.is_disconnected()
        && reply_rx.is_empty()
        && ack_rx.is_disconnected()
        && ack_rx.is_empty()
        && cancel_rx.is_disconnected()
        && cancel_rx.is_empty()
}

fn drain_priority(
    batch: &mut WriteBatch,
    app_rx: &Receiver<Budgeted<WireFrame>>,
    reply_rx: &Receiver<QueuedReply>,
    ack_rx: &Receiver<QueuedAck>,
) {
    if batch.is_full() {
        return;
    }
    while !batch.is_full() {
        let mut ids = [0u128; ACK_BATCH_IDS];
        let mut count = 0;
        while count < ACK_BATCH_IDS {
            match ack_rx.try_recv() {
                Ok(ack) => {
                    ids[count] = ack.id;
                    count += 1;
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        if count == 0 {
            break;
        }
        batch.push_control(crate::codec::encode_ack_batch(&ids[..count]));
    }
    while !batch.is_full() {
        match reply_rx.try_recv() {
            Ok(frame) => batch.push_reply(frame.release()),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
    while !batch.is_full() {
        match app_rx.try_recv() {
            Ok(frame) => batch.push_app(frame.release()),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
}

pub(super) fn drain_cancels(batch: &mut WriteBatch, cancel_rx: &Receiver<u128>) -> bool {
    let before = batch.frame_count();
    for _ in 0..CTRL_Q {
        match cancel_rx.try_recv() {
            Ok(corr) => batch.push_control(encode(&Frame::CancelAsk { corr })),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
    batch.frame_count() != before
}

fn credit_wait(session: &Session) -> Option<Duration> {
    session.credit_return.wait()
}

pub(super) trait FrameSet {
    fn frame_count(&self) -> usize;
    fn frame(&self, index: usize) -> &WireFrame;
}

impl FrameSet for WriteBatch {
    fn frame_count(&self) -> usize {
        WriteBatch::frame_count(self)
    }

    fn frame(&self, index: usize) -> &WireFrame {
        WriteBatch::frame(self, index)
    }
}

async fn write_batch_all<W: AsyncWrite + Unpin>(
    writer: &mut W,
    batch: &WriteBatch,
) -> std::io::Result<()> {
    write_frame_set_all(writer, batch).await
}

#[cfg(test)]
pub(super) async fn write_vectored_all<W: AsyncWrite + Unpin>(
    writer: &mut W,
    frames: &[Bytes],
) -> std::io::Result<()> {
    let frames: Vec<_> = frames.iter().cloned().map(WireFrame::contiguous).collect();
    write_frame_set_all(writer, &frames).await
}

#[cfg(test)]
impl FrameSet for Vec<WireFrame> {
    fn frame_count(&self) -> usize {
        self.len()
    }

    fn frame(&self, index: usize) -> &WireFrame {
        &self[index]
    }
}
