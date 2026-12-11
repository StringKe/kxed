use super::*;
use crate::fabric::codec::{decode_rest, encode, Frame, MAX_FRAME_REST, MAX_REPLY_FRAME};
use crate::fabric::metrics::InboundDrop;
use crate::fabric::types::{
    AskHandlerError, Envelope, EnvelopeParts, InboundMode, MailboxHandler, Reject, ACK_BATCH_IDS,
    APP_INBOUND, BATCH_BYTES, BATCH_FRAMES, CREDIT_BATCH, CTRL_Q, HANDLER_PANIC_PAYLOAD,
    INITIAL_CREDIT, KIND_PLACEMENT_VIEW, PLACEMENT_PROBE_PAYLOAD, PROBE_CREDIT_RESERVE, REPLY_Q,
    SESSION_APP_BYTES,
};
use bytes::Bytes;
use flume::{bounded, Receiver};
use futures_util::FutureExt;
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};
use tokio::io::{AsyncWrite, AsyncWriteExt};

mod ack;
mod cancellation;
mod cipher_interop;
mod credit;
mod hello;
mod lifecycle;
mod presence;
mod read;
mod record;
mod secure;
mod write;

/// 记录 writer 每次写出的密文，并用对端的 snow transport 解回明文供断言：writer 的每次写出同时证明与 snow 互通。
struct RecordedWrites {
    calls: Vec<Vec<u8>>,
    opener: snow::StatelessTransportState,
}

/// 同一次握手里 initiator 按生产路径取 record 发送钥，responder 留成 snow transport。
fn sender_and_snow_opener() -> (RecordKey, snow::StatelessTransportState) {
    let (mut initiator, responder) = noise_pair(&crate::fabric::auth::FabricKey::loopback());
    let (sender, _) = record_keys(
        &mut initiator,
        crate::fabric::auth::HandshakeRole::Initiator,
    );
    (sender, responder.into_stateless_transport_mode().unwrap())
}

impl RecordedWrites {
    /// 全部写出拼接后的明文；允许 record 跨多次写出。
    fn plain(&self) -> Vec<u8> {
        open_records(&self.opener, &mut 0, &self.calls.concat())
    }

    /// 每次写出各自的明文；要求每次写出都是完整 record。
    fn plain_calls(&self) -> Vec<Vec<u8>> {
        let mut nonce = 0;
        self.calls
            .iter()
            .map(|call| open_records(&self.opener, &mut nonce, call))
            .collect()
    }
}

fn open_records(
    opener: &snow::StatelessTransportState,
    nonce: &mut u64,
    mut bytes: &[u8],
) -> Vec<u8> {
    let mut plain = Vec::new();
    while !bytes.is_empty() {
        let len = usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));
        let mut out = vec![0u8; len];
        let count = opener
            .read_message(*nonce, &bytes[2..2 + len], &mut out)
            .expect("record opens");
        plain.extend_from_slice(&out[..count]);
        *nonce += 1;
        bytes = &bytes[2 + len..];
    }
    plain
}

/// 不经 TCP 的加密管道：写端 `RecordWriter` 与读端 `RecordReader` 用一次真实握手 split 出的同一方向密钥。
fn sealed_pipe(
    capacity: usize,
) -> (
    RecordWriter<tokio::io::DuplexStream>,
    RecordReader<tokio::io::DuplexStream>,
) {
    let (sender, receiver) = record_key_pair(&crate::fabric::auth::FabricKey::loopback());
    let (input, output) = tokio::io::duplex(capacity);
    (
        RecordWriter::new(input, sender),
        RecordReader::new(output, receiver),
    )
}

/// 已加密的一段明文，供同步读取测试用。
fn sealed_bytes(plain: &[u8]) -> (Vec<u8>, RecordKey) {
    let (sender, receiver) = record_key_pair(&crate::fabric::auth::FabricKey::loopback());
    let mut sealed = Vec::new();
    seal_records(&sender, &mut 0, plain, &mut sealed).unwrap();
    (sealed, receiver)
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
        self.state.lock().calls.push(input[..count].to_vec());
        Poll::Ready(Ok(count))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

struct WriterHarness {
    session: Arc<PeerSession>,
    app_rx: Receiver<Budgeted<WireFrame>>,
    reply_rx: Receiver<QueuedReply>,
    ack_rx: Receiver<QueuedAck>,
    cancel_rx: Receiver<u128>,
    writer: RecordWriter<RecordingWriter>,
    writes: Arc<Mutex<RecordedWrites>>,
    sender: RecordKey,
}

fn writer_harness(max: usize) -> WriterHarness {
    let (app_tx, app_rx) = bounded::<Budgeted<WireFrame>>(APP_INBOUND);
    let (reply_tx, reply_rx) = bounded::<QueuedReply>(REPLY_Q);
    let (ack_tx, ack_rx) = bounded::<QueuedAck>(CTRL_Q * ACK_BATCH_IDS);
    let (cancel_tx, cancel_rx) = bounded::<u128>(crate::fabric::types::ASK_SLOTS);
    let metrics = Arc::new(Metrics::default());
    let (sender, opener) = sender_and_snow_opener();
    let writes = Arc::new(Mutex::new(RecordedWrites {
        calls: Vec::new(),
        opener,
    }));
    let session = Arc::new(PeerSession {
        peer: NodeId(2),
        generation: 1,
        capabilities: ProcessCapabilities::ALL,
        outbound_credit: OutboundCredit::new(INITIAL_CREDIT),
        app_tx: Mutex::new(Some(app_tx)),
        reply_tx: Mutex::new(Some(reply_tx)),
        ack_tx: Mutex::new(Some(ack_tx)),
        cancel_tx: Mutex::new(Some(cancel_tx)),
        control_notify: Notify::new(),
        credit_return: CreditReturn::new(),
        pause_app: AtomicBool::new(false),
        acceptance: PeerAcceptance::new(),
        departure_pending: AtomicBool::new(false),
        departure_done: Notify::new(),
        departure_hook: OnceLock::new(),
        peer_task_gates: AtomicU8::new(TaskAdmissionGates::OPEN.bits()),
        closed: AtomicBool::new(false),
        shape_mismatch: false,
        route_token: OnceLock::new(),
        close_notify: Notify::new(),
        asks: Arc::new(AskTable::new(metrics.clone())),
        acks: Arc::new(AckTable::new(metrics.clone())),
        metrics: metrics.clone(),
        failure_hook: Arc::new(|_| {}),
        accepting: Arc::new(|_| true),
        inbound: InboundTracker::default(),
        outbound_app_budget: LeaseBudget::new(SESSION_APP_BYTES),
        inbound_app_budget: LeaseBudget::new(SESSION_APP_BYTES),
        reply_slots: Arc::new(Semaphore::new(REPLY_Q)),
        ask_lanes: AskLanes::new(),
        ask_tasks: crate::fabric::executor::AskExecutor::default(),
        reply_budget: LeaseBudget::new(REPLY_Q * MAX_REPLY_FRAME),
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
        writer: RecordWriter::new(
            RecordingWriter {
                state: writes.clone(),
                max,
            },
            sender.clone(),
        ),
        writes,
        sender,
    }
}

fn start_writer(
    harness: WriterHarness,
) -> (Arc<PeerSession>, Arc<Mutex<RecordedWrites>>, JoinHandle<()>) {
    let WriterHarness {
        session,
        app_rx,
        reply_rx,
        ack_rx,
        cancel_rx,
        writer: output,
        writes,
        ..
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
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(500);
    while tokio::time::Instant::now() < deadline {
        if condition() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    assert!(condition(), "condition did not become true");
}

async fn stop_writer(session: Arc<PeerSession>, task: JoinHandle<()>) {
    session.close(CloseReason::Shutdown);
    task.await.unwrap();
}

async fn enqueue_reply(session: &PeerSession, frame: Bytes) {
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
