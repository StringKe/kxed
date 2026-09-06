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
    ack_rx: Receiver<u128>,
    cancel_rx: Receiver<u128>,
    writer: RecordingWriter,
    writes: Arc<Mutex<RecordedWrites>>,
}

fn writer_harness(max: usize) -> WriterHarness {
    let (app_tx, app_rx) = bounded::<Budgeted<WireFrame>>(APP_INBOUND);
    let (reply_tx, reply_rx) = bounded::<QueuedReply>(REPLY_Q);
    let (ack_tx, ack_rx) = bounded::<u128>(CTRL_Q * ACK_BATCH_IDS);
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
        route_token: OnceLock::new(),
        close_hook: OnceLock::new(),
        app_q_len: AtomicU64::new(0),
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
        session_ask_handlers: Arc::new(Semaphore::new(SESSION_ASK_HANDLERS)),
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
    session.close();
    task.await.unwrap();
}

async fn enqueue_reply(session: &Session, frame: Bytes) {
    session
        .try_reserve_reply()
        .unwrap()
        .enqueue(session, WireFrame::contiguous(frame))
        .unwrap();
}

#[test]
fn reply_capacity_exhaustion_is_nonblocking() {
    let harness = writer_harness(usize::MAX);
    let mut permits = Vec::with_capacity(REPLY_Q);
    for _ in 0..REPLY_Q {
        permits.push(harness.session.try_reserve_reply().unwrap());
    }
    assert!(matches!(
        harness.session.try_reserve_reply(),
        Err(Reject::Busy)
    ));
}

#[tokio::test(start_paused = true)]
async fn single_frame_waits_for_one_millisecond_deadline() {
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    session
        .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"one"))
        .unwrap();
    wait_until(|| session.app_q_len.load(Ordering::Relaxed) == 0).await;
    assert!(writes.lock().bytes.is_empty());

    tokio::time::advance(Duration::from_micros(999)).await;
    tokio::task::yield_now().await;
    assert!(writes.lock().bytes.is_empty());
    tokio::time::advance(Duration::from_micros(1)).await;
    wait_until(|| !writes.lock().bytes.is_empty()).await;
    assert_eq!(writes.lock().bytes, b"one");
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn thirty_two_frames_flush_without_advancing_time() {
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    for _ in 0..BATCH_FRAMES - 1 {
        session
            .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"x"))
            .unwrap();
    }
    wait_until(|| session.app_q_len.load(Ordering::Relaxed) == 0).await;
    assert!(writes.lock().bytes.is_empty());
    let now = tokio::time::Instant::now();

    session
        .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"x"))
        .unwrap();
    wait_until(|| !writes.lock().calls.is_empty()).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(writes.lock().calls[0].len(), BATCH_FRAMES);
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn eight_kib_flushes_without_advancing_time() {
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    session
        .enqueue_app(
            crate::types::KIND_RESIDENT_CALL,
            Bytes::from(vec![b'a'; BATCH_BYTES - 1]),
        )
        .unwrap();
    wait_until(|| session.app_q_len.load(Ordering::Relaxed) == 0).await;
    assert!(writes.lock().bytes.is_empty());
    let now = tokio::time::Instant::now();

    session
        .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"b"))
        .unwrap();
    wait_until(|| !writes.lock().calls.is_empty()).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(writes.lock().bytes.len(), BATCH_BYTES);
    stop_writer(session, task).await;
}

#[tokio::test]
async fn vectored_writer_handles_partial_writes() {
    let mut harness = writer_harness(3);
    let frames = [Bytes::from_static(b"abcd"), Bytes::from_static(b"efghi")];
    write_vectored_all(&mut harness.writer, &frames)
        .await
        .unwrap();
    assert_eq!(harness.writes.lock().bytes, b"abcdefghi");
    assert!(harness.writes.lock().calls.len() >= 3);
}

#[tokio::test(start_paused = true)]
async fn due_credit_is_separate_and_replies_bypass_a_full_application_queue() {
    let harness = writer_harness(usize::MAX);
    harness.session.release_credit(CREDIT_BATCH);
    for _ in 0..BATCH_FRAMES {
        enqueue_reply(&harness.session, Bytes::from_static(b"reply")).await;
    }
    for _ in 0..APP_INBOUND {
        harness
            .session
            .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"app"))
            .unwrap();
    }
    let credit = encode(&Frame::Credit(CREDIT_BATCH));
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() >= 2).await;

    {
        let state = writes.lock();
        assert_eq!(state.calls[0][0], credit);
        assert_eq!(state.calls[0].len(), 1);
        assert_eq!(state.calls[1].len(), BATCH_FRAMES);
        assert!(state.calls[1].iter().all(|frame| frame == b"reply"));
    }
    assert_eq!(session.credit_return.pending(), 0);
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn reply_tail_keeps_its_deadline_after_due_credit() {
    let harness = writer_harness(usize::MAX);
    harness.session.release_credit(CREDIT_BATCH);
    for _ in 0..BATCH_FRAMES - 1 {
        enqueue_reply(&harness.session, Bytes::from_static(b"reply")).await;
    }
    let (session, writes, task) = start_writer(harness);
    wait_until(|| !writes.lock().calls.is_empty()).await;
    tokio::task::yield_now().await;
    assert_eq!(writes.lock().calls.len(), 1);

    tokio::time::advance(Duration::from_micros(999)).await;
    tokio::task::yield_now().await;
    assert_eq!(writes.lock().calls.len(), 1);
    tokio::time::advance(Duration::from_micros(1)).await;
    wait_until(|| writes.lock().calls.len() == 2).await;
    assert_eq!(writes.lock().calls[1].len(), BATCH_FRAMES - 1);
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn ask_cancel_control_precedes_credit_and_application_frames() {
    let harness = writer_harness(usize::MAX);
    harness.session.release_credit(CREDIT_BATCH);
    harness
        .session
        .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"app"))
        .unwrap();
    harness.session.queue_ask_cancel(9);
    let cancel = encode(&Frame::CancelAsk { corr: 9 });
    let credit = encode(&Frame::Credit(CREDIT_BATCH));
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() >= 2).await;
    {
        let state = writes.lock();
        assert_eq!(state.calls[0], vec![cancel.to_vec()]);
        assert_eq!(state.calls[1], vec![credit.to_vec()]);
    }
    stop_writer(session, task).await;
}

#[test]
fn ask_cancel_is_inserted_before_an_already_full_application_batch() {
    let mut batch = WriteBatch::new();
    for _ in 0..BATCH_FRAMES {
        batch.push_app(WireFrame::contiguous(Bytes::from_static(b"app")));
    }
    let (sender, receiver) = bounded(1);
    sender.try_send(9).unwrap();
    assert!(drain_cancels(&mut batch, &receiver));
    assert_eq!(
        batch.frame(0).segment(0),
        &encode(&Frame::CancelAsk { corr: 9 })
    );
}
