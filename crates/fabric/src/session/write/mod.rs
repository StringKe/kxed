mod vectored;

use vectored::write_frame_set_all;

use super::*;

pub(super) struct WriteBatch {
    controls: Vec<WireFrame>,
    replies: Vec<WireFrame>,
    applications: Vec<WireFrame>,
    bytes: usize,
    deadline: Option<tokio::time::Instant>,
    flush_now: bool,
}

impl WriteBatch {
    pub(super) fn new() -> Self {
        Self {
            controls: Vec::new(),
            replies: Vec::new(),
            applications: Vec::with_capacity(BATCH_FRAMES),
            bytes: 0,
            deadline: None,
            flush_now: false,
        }
    }

    fn start(&mut self, frame_len: usize) {
        if self.frame_count() == 0 {
            self.deadline = Some(tokio::time::Instant::now() + CREDIT_FLUSH);
        }
        self.bytes += frame_len;
    }

    fn push_control(&mut self, frame: Bytes) {
        self.start(frame.len());
        self.controls.push(WireFrame::contiguous(frame));
    }

    fn push_reply(&mut self, frame: WireFrame) {
        self.start(frame.len());
        self.replies.push(frame);
        self.flush_now = true;
    }

    pub(super) fn push_app(&mut self, frame: WireFrame) {
        self.start(frame.len());
        self.flush_now |= frame.is_ask();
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

    fn is_due(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| deadline <= tokio::time::Instant::now())
    }

    fn clear(&mut self) {
        self.controls.clear();
        self.replies.clear();
        self.applications.clear();
        self.bytes = 0;
        self.deadline = None;
        self.flush_now = false;
    }
}

pub(super) async fn writer<W: AsyncWrite + Unpin>(
    session: Arc<Session>,
    mut writer: W,
    app_rx: Receiver<Budgeted<WireFrame>>,
    reply_rx: Receiver<QueuedReply>,
    ack_rx: Receiver<u128>,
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
            if write_batch_all(&mut writer, &batch).await.is_err() {
                session.close();
                return;
            }
            batch.clear();
            continue;
        }
        if let Some(count) = session.take_due_credit() {
            if writer
                .write_all(&encode(&Frame::Credit(count)))
                .await
                .is_err()
            {
                session.close();
                return;
            }
            continue;
        }
        // 必须早于 outbound_drained：session 已关闭时这一轮就是最后一轮，
        // 排在后面的 Departing 永远写不出去，对端只剩 EOF 可看。
        if session.take_pending_departure() {
            let written = writer.write_all(&encode(&Frame::Departing)).await;
            session.finish_departure();
            if written.is_err() {
                session.close();
                return;
            }
            continue;
        }
        drain_priority(&session, &mut batch, &app_rx, &reply_rx, &ack_rx);
        if outbound_drained(&session, &batch, &app_rx, &reply_rx, &ack_rx, &cancel_rx) {
            return;
        }
        // 请求和应答不能为凑批各等待一个 timer tick。
        if !batch.is_empty() && (batch.flush_now || batch.is_full() || batch.is_due()) {
            if write_batch_all(&mut writer, &batch).await.is_err() {
                session.close();
                return;
            }
            batch.clear();
            continue;
        }

        let deadline = next_deadline(&session, &batch);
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

fn outbound_drained(
    session: &Session,
    batch: &WriteBatch,
    app_rx: &Receiver<Budgeted<WireFrame>>,
    reply_rx: &Receiver<QueuedReply>,
    ack_rx: &Receiver<u128>,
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
    session: &Session,
    batch: &mut WriteBatch,
    app_rx: &Receiver<Budgeted<WireFrame>>,
    reply_rx: &Receiver<QueuedReply>,
    ack_rx: &Receiver<u128>,
) {
    if batch.is_full() {
        return;
    }
    while !batch.is_full() {
        let mut ids = [0u128; ACK_BATCH_IDS];
        let mut count = 0;
        while count < ACK_BATCH_IDS {
            match ack_rx.try_recv() {
                Ok(id) => {
                    ids[count] = id;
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
            Ok(frame) => {
                session.app_q_len.fetch_sub(1, Ordering::Relaxed);
                batch.push_app(frame.release());
            }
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

fn next_deadline(session: &Session, batch: &WriteBatch) -> Option<tokio::time::Instant> {
    let credit_deadline = credit_wait(session).map(|wait| tokio::time::Instant::now() + wait);
    match (batch.deadline, credit_deadline) {
        (Some(batch), Some(credit)) => Some(batch.min(credit)),
        (Some(batch), None) => Some(batch),
        (None, Some(credit)) => Some(credit),
        (None, None) => None,
    }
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
