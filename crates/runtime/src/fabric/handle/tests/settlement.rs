use super::*;
use crate::fabric::metrics::WARN_INTERVAL;
use std::pin::Pin;

struct PendingAsk {
    started: Arc<Notify>,
}

impl MailboxHandler for PendingAsk {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        let started = self.started.clone();
        Box::pin(async move {
            started.notify_one();
            std::future::pending().await
        })
    }
}

async fn local_pair(handler: Arc<dyn MailboxHandler>) -> (FabricHandle, FabricHandle) {
    let left = boot_inner(
        FabricSettings::with_ephemeral_ports().expect("settlement config"),
        handler,
        false,
        Arc::new(|| true),
    )
    .await
    .expect("settlement fabric");
    let right = boot_inner(
        FabricSettings::with_ephemeral_ports().expect("settlement config"),
        CountingHandler::new(),
        false,
        Arc::new(|| true),
    )
    .await
    .expect("settlement fabric");
    connect_direct(&left, &right)
        .await
        .expect("settlement session");
    (left, right)
}

async fn wait_for(label: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{label}"));
}

/// corr 从 1 起自增且完全可预测，所以任何一条 session 的对端都能猜到本机在途 ask 的 corr。伪造的 Reply 必须被丢弃，本机 ask 继续等真结果。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_session_cannot_settle_a_local_ask() {
    let started = Arc::new(Notify::new());
    let handler = Arc::new(PendingAsk {
        started: started.clone(),
    });
    let (left, right) = local_pair(handler).await;
    let corr = u128::from(left.inner.next_id.load(Ordering::Relaxed));
    let asking = left.clone();
    let ask = tokio::spawn(async move {
        asking
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    tokio::time::timeout(EVENT_LIMIT, started.notified())
        .await
        .expect("local ask handler never started");

    let session = right
        .inner
        .sessions
        .lock()
        .get(&left.local_id())
        .cloned()
        .expect("peer session");
    for _ in 0..3 {
        session
            .enqueue_app(
                KIND_RESIDENT_CALL,
                crate::fabric::codec::encode(&Frame::Reply {
                    corr,
                    ok: true,
                    parts: ReplyParts::plain(Bytes::from_static(b"forged")).expect("forged reply"),
                }),
            )
            .expect("forged reply enqueued");
    }

    wait_for("every forged reply must be counted", || {
        left.metrics().foreign_settle.load(Ordering::Relaxed) == 3
    })
    .await;
    assert!(!ask.is_finished(), "a forged Reply settled a local ask");
    assert_eq!(
        left.metrics()
            .record_foreign_settle(Instant::now() + WARN_INTERVAL),
        Some(2),
        "three forged replies must leave one warn and two suppressed"
    );

    ask.abort();
    left.shutdown().await;
    right.shutdown().await;
}

/// 重复入站 session 被 install_session 拒绝时只能退休它自己：同一 peer 上那条健康 session 的在途 ask 不得被结算成不可重试的 Interrupted。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rejected_duplicate_session_keeps_the_live_session_asks() {
    let started = Arc::new(Notify::new());
    let dialer = FabricHandle::boot(
        controlled_config(100, "settlement-duplicate"),
        Arc::new(PendingAsk {
            started: started.clone(),
        }),
    )
    .await
    .expect("dialer fabric");
    let mut acceptor_config = controlled_config(200, "settlement-duplicate");
    acceptor_config.seeds = vec![dialer.gossip_advertise().expect("gossip").to_string()];
    acceptor_config.placement_quorum = 2;
    let acceptor = FabricHandle::boot(acceptor_config, CountingHandler::new())
        .await
        .expect("acceptor fabric");
    wait_for_pair(&dialer, &acceptor).await;

    let peer = dialer.local_id();
    let asking = acceptor.clone();
    let ask = tokio::spawn(async move {
        asking
            .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    tokio::time::timeout(EVENT_LIMIT, started.notified())
        .await
        .expect("remote ask handler never started");
    let live = current_session(&acceptor, peer).expect("live session");
    let refusals = || {
        acceptor
            .metrics()
            .accept_peer_reject
            .load(Ordering::Acquire)
    };
    let refused_before = refusals();

    let duplicate = TcpStream::connect(acceptor.cluster_advertise().expect("fabric addr"))
        .await
        .expect("duplicate connection");
    let (mut duplicate, _, _) = exchange_hello(
        duplicate,
        PeerHello {
            node: peer,
            generation: dialer.local_generation(),
            capabilities: dialer.capabilities(),
            task_gates: dialer.task_admission_gates(),
        },
        &WireShapes::default(),
        &dialer.inner.fabric_keys,
        HandshakeRole::Initiator,
    )
    .await
    .expect("duplicate hello");
    let refused = confirm_admission(&mut duplicate, HandshakeRole::Initiator, true)
        .await
        .expect_err("a duplicate of an open session is refused at admission");
    assert_eq!(refused.kind(), std::io::ErrorKind::ConnectionRefused);

    // 拒绝计数在 acceptor 处理完这条重复连接后才加一，此后它不会再动在途 ask。
    wait_for("the acceptor did not finish refusing the duplicate", || {
        refusals() > refused_before
    })
    .await;
    assert_eq!(
        acceptor.metrics().ask_in_flight.load(Ordering::Acquire),
        1,
        "a rejected duplicate session settled the live session in-flight ask"
    );
    assert!(!ask.is_finished());
    assert!(!live.is_closed(), "the live session was retired");
    assert_eq!(acceptor.session_count(), 1);

    ask.abort();
    drop(duplicate);
    acceptor.shutdown().await;
    dialer.shutdown().await;
}
