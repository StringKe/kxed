use super::*;
use crate::codec::{decode_rest, encode, Frame, MAX_FRAME_REST, MAX_REPLY_FRAME};
use crate::metrics::InboundDrop;
use crate::types::{
    AskHandlerError, Envelope, EnvelopeParts, InboundMode, MailboxHandler, Reject, ACK_BATCH_IDS,
    APP_INBOUND, BATCH_BYTES, BATCH_FRAMES, CREDIT_BATCH, CTRL_Q, HANDLER_PANIC_PAYLOAD,
    INITIAL_CREDIT, KIND_PLACEMENT_VIEW, PLACEMENT_PROBE_PAYLOAD, PROBE_CREDIT_RESERVE, REPLY_Q,
    SESSION_APP_BYTES,
};
use bytes::{Bytes, BytesMut};
use flume::{bounded, Receiver};
use futures_util::FutureExt;
use std::collections::HashSet;
use std::future::Future;
use std::io::IoSlice;
use std::pin::Pin;
use std::sync::atomic::AtomicUsize;
use std::task::{Context, Poll};
use tokio::io::{AsyncWrite, AsyncWriteExt};

mod ack;
mod cancellation;
mod credit;
mod hello;
mod lifecycle;
mod presence;
mod read;
mod write;

#[derive(Default)]
struct RecordedWrites {
    bytes: Vec<u8>,
    calls: Vec<Vec<Vec<u8>>>,
}

struct RecordingWriter {
    state: Arc<Mutex<RecordedWrites>>,
    max: usize,
}

impl AsyncWrite for RecordingWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        input: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let count = input.len().min(self.max);
        let chunk = input[..count].to_vec();
        let mut state = self.state.lock();
        state.bytes.extend_from_slice(&chunk);
        state.calls.push(vec![chunk]);
        Poll::Ready(Ok(count))
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        inputs: &[IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        let mut remaining = self.max;
        let mut written = 0usize;
        let mut chunks = Vec::new();
        for input in inputs {
            let count = input.len().min(remaining);
            let chunk = input[..count].to_vec();
            chunks.push(chunk);
            written += count;
            remaining -= count;
            if remaining == 0 || count < input.len() {
                break;
            }
        }
        let mut state = self.state.lock();
        for chunk in &chunks {
            state.bytes.extend_from_slice(chunk);
        }
        state.calls.push(chunks);
        Poll::Ready(Ok(written))
    }

    fn is_write_vectored(&self) -> bool {
        true
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

struct WriterHarness {
    session: Arc<Session>,
    app_rx: Receiver<Budgeted<WireFrame>>,
    reply_rx: Receiver<QueuedReply>,
    ack_rx: Receiver<QueuedAck>,
    cancel_rx: Receiver<u128>,
    writer: RecordingWriter,
    writes: Arc<Mutex<RecordedWrites>>,
}

fn writer_harness(max: usize) -> WriterHarness {
    let (app_tx, app_rx) = bounded::<Budgeted<WireFrame>>(APP_INBOUND);
    let (reply_tx, reply_rx) = bounded::<QueuedReply>(REPLY_Q);
    let (ack_tx, ack_rx) = bounded::<QueuedAck>(CTRL_Q * ACK_BATCH_IDS);
    let (cancel_tx, cancel_rx) = bounded::<u128>(crate::types::ASK_SLOTS);
    let metrics = Arc::new(Metrics::default());
    let writes = Arc::new(Mutex::new(RecordedWrites::default()));
    let session = Arc::new(Session {
        peer: NodeId(2),
        generation: 1,
        capabilities: NodeCapabilities::ALL,
        outbound_credit: AtomicU32::new(INITIAL_CREDIT),
        app_tx: Mutex::new(Some(app_tx)),
        reply_tx: Mutex::new(Some(reply_tx)),
        ack_tx: Mutex::new(Some(ack_tx)),
        cancel_tx: Mutex::new(Some(cancel_tx)),
        control_notify: Notify::new(),
        credit_return: CreditReturn::new(),
        pause_app: AtomicBool::new(false),
        peer_accepting: AtomicBool::new(true),
        peer_departed: AtomicBool::new(false),
        departure_pending: AtomicBool::new(false),
        departure_done: Notify::new(),
        departure_hook: OnceLock::new(),
        peer_task_gates: AtomicU8::new(TaskAdmissionGates::OPEN.bits()),
        closed: AtomicBool::new(false),
        shape_mismatch: Box::default(),
        route_token: OnceLock::new(),
        close_notify: Notify::new(),
        asks: Arc::new(AskTable::new(metrics.clone())),
        acks: Arc::new(AckTable::new(metrics.clone())),
        metrics: metrics.clone(),
        failure_hook: Arc::new(|_| {}),
        accepting: Arc::new(|_| true),
        inbound: InboundTracker::default(),
        outbound_app_budget: ByteBudget::new(SESSION_APP_BYTES),
        inbound_app_budget: ByteBudget::new(SESSION_APP_BYTES),
        reply_slots: Arc::new(Semaphore::new(REPLY_Q)),
        ask_lanes: AskLanes::new(),
        ask_tasks: crate::executor::AskExecutor::default(),
        reply_budget: ByteBudget::new(REPLY_Q * MAX_REPLY_FRAME),
        aborted: AtomicBool::new(false),
        next_task: AtomicU64::new(1),
        tasks: Mutex::new(HashMap::new()),
        remote_asks: Arc::new(RemoteAskRegistry::new(metrics.clone())),
    });
    WriterHarness {
        session,
        app_rx,
        reply_rx,
        ack_rx,
        cancel_rx,
        writer: RecordingWriter {
            state: writes.clone(),
            max,
        },
        writes,
    }
}

fn start_writer(
    harness: WriterHarness,
) -> (Arc<Session>, Arc<Mutex<RecordedWrites>>, JoinHandle<()>) {
    let WriterHarness {
        session,
        app_rx,
        reply_rx,
        ack_rx,
        cancel_rx,
        writer: output,
        writes,
    } = harness;
    let writer_session = session.clone();
    let task = tokio::spawn(async move {
        writer(writer_session, output, app_rx, reply_rx, ack_rx, cancel_rx).await;
    });
    (session, writes, task)
}

async fn wait_until(mut condition: impl FnMut() -> bool) {
    for _ in 0..100 {
        if condition() {
            return;
        }
        tokio::task::yield_now().await;
    }
    assert!(condition(), "condition did not become true");
}

async fn stop_writer(session: Arc<Session>, task: JoinHandle<()>) {
    session.close(CloseReason::Shutdown);
    task.await.unwrap();
}

async fn enqueue_reply(session: &Session, frame: Bytes) {
    session
        .try_reserve_reply()
        .unwrap()
        .enqueue(
            session,
            WireFrame::contiguous(frame),
            session.credit_return.lease(),
        )
        .unwrap();
}
