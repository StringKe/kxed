use super::*;

struct OverflowHandler {
    barrier_started: AtomicBool,
    barrier_done: AtomicBool,
    admitted_tells: AtomicU64,
    admitted_asks: AtomicU64,
    executed_asks: AtomicU64,
    processed: Mutex<Vec<u64>>,
    changed: Notify,
    barrier_release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl OverflowHandler {
    const BARRIER: u64 = u64::MAX;

    fn new() -> (Arc<Self>, std::sync::mpsc::Sender<()>) {
        let (release, receiver) = std::sync::mpsc::channel();
        (
            Arc::new(Self {
                barrier_started: AtomicBool::new(false),
                barrier_done: AtomicBool::new(false),
                admitted_tells: AtomicU64::new(0),
                admitted_asks: AtomicU64::new(0),
                executed_asks: AtomicU64::new(0),
                processed: Mutex::new(Vec::new()),
                changed: Notify::new(),
                barrier_release: std::sync::Mutex::new(receiver),
            }),
            release,
        )
    }

    async fn wait_for(&self, counter: &AtomicU64, expected: u64) {
        while counter.load(Ordering::Acquire) < expected {
            self.changed.notified().await;
        }
    }

    async fn wait_flag(&self, flag: &AtomicBool) {
        while !flag.load(Ordering::Acquire) {
            self.changed.notified().await;
        }
    }

    async fn wait_processed(&self, expected: usize) {
        while self.processed.lock().len() < expected {
            self.changed.notified().await;
        }
    }
}

impl MailboxHandler for OverflowHandler {
    fn admit(&self, mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        match mode {
            InboundMode::RemoteTell if decode_sequence(&envelope.payload) != Self::BARRIER => {
                self.admitted_tells.fetch_add(1, Ordering::Release);
            }
            InboundMode::RemoteAsk => {
                self.admitted_asks.fetch_add(1, Ordering::Release);
            }
            _ => return Ok(()),
        }
        self.changed.notify_one();
        Ok(())
    }

    fn on_tell(&self, envelope: Envelope) {
        let sequence = decode_sequence(&envelope.payload);
        if sequence == Self::BARRIER {
            self.barrier_started.store(true, Ordering::Release);
            self.changed.notify_one();
            self.barrier_release
                .lock()
                .expect("barrier receiver lock")
                .recv()
                .expect("barrier release");
            self.barrier_done.store(true, Ordering::Release);
        } else {
            self.processed.lock().push(sequence);
        }
        self.changed.notify_one();
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.executed_asks.fetch_add(1, Ordering::Release);
        Box::pin(async move { Ok(envelope.payload) })
    }
}

fn encode_sequence(sequence: u64) -> Bytes {
    Bytes::copy_from_slice(&sequence.to_le_bytes())
}

fn decode_sequence(payload: &Bytes) -> u64 {
    u64::from_le_bytes(payload.as_ref().try_into().expect("sequence payload"))
}

async fn pause_inbound_consumer(
    sender: &FabricHandle,
    receiver: &FabricHandle,
    handler: &OverflowHandler,
    release: std::sync::mpsc::Sender<()>,
) {
    let peer = receiver.local_id();
    sender
        .tell(
            Dest::Node(peer),
            40,
            encode_sequence(OverflowHandler::BARRIER),
        )
        .expect("barrier Tell");
    handler.wait_flag(&handler.barrier_started).await;
    receiver.pause_all_peers(true);
    release.send(()).expect("release barrier Tell");
    handler.wait_flag(&handler.barrier_done).await;
    wait_credit_settled(sender, peer).await;
}

/// 普通 Tell 用不到探针保留的那条信用，要多发一帧就得多授予同样条数。
const EXTRA_TEST_CREDIT: u32 = 1 + crate::fabric::types::PROBE_CREDIT_RESERVE;

// 额外授予的信用要在对端归还后收回：否则窗口结算到 INITIAL_CREDIT 以上，发送端按协议违规关闭 session。
async fn reclaim_test_credit(sender: &FabricHandle, peer: NodeId) {
    let mut reclaimed = 0;
    while reclaimed < EXTRA_TEST_CREDIT {
        let taken = sender
            .inner
            .sessions
            .lock()
            .get(&peer)
            .expect("sender session")
            .take_test_credit();
        if taken {
            reclaimed += 1;
        } else {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

async fn wait_credit_settled(sender: &FabricHandle, peer: NodeId) {
    while sender.outbound_credit(peer) != crate::fabric::types::INITIAL_CREDIT {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn tell_when_ready(sender: &FabricHandle, peer: NodeId, sequence: u64) {
    loop {
        match sender.tell(Dest::Node(peer), 40, encode_sequence(sequence)) {
            Ok(()) => return,
            Err(Reject::Busy) => tokio::time::sleep(Duration::from_millis(5)).await,
            Err(error) => panic!("unexpected Tell error: {error:?}"),
        }
    }
}

// yield_now 自旋会打满一个 worker 并与被测的 reader、handler 抢同一组线程；
// 通过的运行仍在毫秒级完成，长超时只在真失败时才等满。
async fn wait_for_drop(handle: &FabricHandle, expected: u64) {
    while handle.metrics().inbound_drop_total() < expected {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inbound_overflow_drops_oldest_tell_and_keeps_current_frame() {
    let (handler, release) = OverflowHandler::new();
    let (sender, receiver) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .expect("Fabric pair");
    let peer = receiver.local_id();
    tokio::time::timeout(
        EVENT_LIMIT,
        pause_inbound_consumer(&sender, &receiver, handler.as_ref(), release),
    )
    .await
    .expect("consumer pause barrier");
    sender
        .inner
        .sessions
        .lock()
        .get(&peer)
        .expect("sender session")
        .grant_test_credit(EXTRA_TEST_CREDIT);

    tokio::time::timeout(EVENT_LIMIT, async {
        for sequence in 0..=crate::fabric::types::APP_INBOUND as u64 {
            tell_when_ready(&sender, peer, sequence).await;
        }
        handler
            .wait_for(
                &handler.admitted_tells,
                crate::fabric::types::APP_INBOUND as u64 + 1,
            )
            .await;
        wait_for_drop(&receiver, 1).await;
        reclaim_test_credit(&sender, peer).await;
    })
    .await
    .expect("inbound Tell overflow");

    assert_eq!(
        receiver
            .metrics()
            .inbound_drop_count(crate::fabric::metrics::InboundDrop::DropOldest),
        1
    );
    assert_eq!(receiver.metrics().inbound_drop_total(), 1);
    assert_eq!(sender.session_count(), 1);
    assert_eq!(receiver.session_count(), 1);
    receiver.pause_all_peers(false);
    tokio::time::timeout(
        EVENT_LIMIT,
        handler.wait_processed(crate::fabric::types::APP_INBOUND),
    )
    .await
    .expect("remaining Tell delivery");
    assert_eq!(
        *handler.processed.lock(),
        (1..=crate::fabric::types::APP_INBOUND as u64).collect::<Vec<_>>()
    );
    tokio::time::timeout(EVENT_LIMIT, wait_credit_settled(&sender, peer))
        .await
        .expect("credit window settles");
    assert_eq!(sender.session_count(), 1);
    assert_eq!(receiver.session_count(), 1);

    sender.shutdown().await;
    receiver.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inbound_overflow_replies_busy_when_oldest_ask_is_dropped() {
    let (handler, release) = OverflowHandler::new();
    let (sender, receiver) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .expect("Fabric pair");
    let peer = receiver.local_id();
    tokio::time::timeout(
        EVENT_LIMIT,
        pause_inbound_consumer(&sender, &receiver, handler.as_ref(), release),
    )
    .await
    .expect("consumer pause barrier");
    sender
        .inner
        .sessions
        .lock()
        .get(&peer)
        .expect("sender session")
        .grant_test_credit(EXTRA_TEST_CREDIT);

    let ask_sender = sender.clone();
    let ask = tokio::spawn(async move {
        ask_sender
            .ask(
                Dest::Node(peer),
                40,
                encode_sequence(9_999),
                Duration::from_secs(5),
            )
            .await
    });
    tokio::time::timeout(EVENT_LIMIT, async {
        handler.wait_for(&handler.admitted_asks, 1).await;
        for sequence in 0..crate::fabric::types::APP_INBOUND as u64 {
            tell_when_ready(&sender, peer, sequence).await;
        }
        handler
            .wait_for(
                &handler.admitted_tells,
                crate::fabric::types::APP_INBOUND as u64,
            )
            .await;
        wait_for_drop(&receiver, 1).await;
        reclaim_test_credit(&sender, peer).await;
    })
    .await
    .expect("inbound Ask overflow");
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, ask)
            .await
            .expect("Ask Busy reply")
            .expect("Ask task"),
        Err(AskError::Busy)
    );
    assert_eq!(handler.executed_asks.load(Ordering::Acquire), 0);
    assert_eq!(
        receiver
            .metrics()
            .inbound_drop_count(crate::fabric::metrics::InboundDrop::DropOldest),
        1
    );
    assert_eq!(receiver.metrics().inbound_drop_total(), 1);
    assert_eq!(sender.metrics().ask_reject_count(&AskError::Busy), 1);
    assert_eq!(receiver.session_count(), 1);

    receiver.pause_all_peers(false);
    tokio::time::timeout(
        EVENT_LIMIT,
        handler.wait_processed(crate::fabric::types::APP_INBOUND),
    )
    .await
    .expect("remaining Tell delivery");
    assert_eq!(
        *handler.processed.lock(),
        (0..crate::fabric::types::APP_INBOUND as u64).collect::<Vec<_>>()
    );
    tokio::time::timeout(EVENT_LIMIT, wait_credit_settled(&sender, peer))
        .await
        .expect("credit window settles");
    assert_eq!(sender.session_count(), 1);
    assert_eq!(receiver.session_count(), 1);

    sender.shutdown().await;
    receiver.shutdown().await;
}
