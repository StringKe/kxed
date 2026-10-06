use super::*;

#[test]
fn busy_ratio_warning_uses_a_strict_ten_percent_threshold() {
    assert!(!busy_ratio_exceeds_threshold(0, 0));
    assert!(!busy_ratio_exceeds_threshold(90, 10));
    assert!(busy_ratio_exceeds_threshold(89, 11));
    assert!(busy_ratio_exceeds_threshold(u64::MAX, u64::MAX));
}

#[test]
fn actual_port_preserves_advertised_ip() {
    let advertised = SocketAddr::new(std::net::IpAddr::from([10, 1, 2, 3]), 0);
    let actual = SocketAddr::new(std::net::IpAddr::from([0, 0, 0, 0]), 43123);
    assert_eq!(
        advertised_with_actual_port(advertised, actual),
        "10.1.2.3:43123".parse().unwrap()
    );
}

#[tokio::test]
async fn seedless_default_processes_share_a_host_on_ephemeral_loopback_ports() {
    let mut handles = Vec::new();
    for _ in 0..2 {
        let config = FabricConfig::from_vars(|_| None).unwrap();
        let handle = FabricHandle::boot(config, CountingHandler::new())
            .await
            .unwrap();
        handles.push(handle);
    }
    for handle in &handles {
        let cluster = handle.cluster_advertise().unwrap();
        let gossip = handle.gossip_advertise().unwrap();
        assert!(cluster.ip().is_loopback() && gossip.ip().is_loopback());
        assert_ne!(cluster.port(), 0);
        assert_ne!(gossip.port(), 0);
        assert_eq!(handle.live_nodes(), vec![handle.local_id()]);
        assert!(handle.inner.sessions.lock().is_empty());
    }
    assert_ne!(
        handles[0].cluster_advertise(),
        handles[1].cluster_advertise()
    );
    assert_ne!(handles[0].gossip_advertise(), handles[1].gossip_advertise());
    for handle in handles {
        handle.shutdown().await;
    }
}

#[tokio::test]
async fn completed_background_tasks_release_registry_capacity() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    let baseline = handle.inner.tasks.lock().len();
    let completed = Arc::new(AtomicU64::new(0));
    for _ in baseline..FABRIC_TASK_SLOTS {
        let completed = completed.clone();
        assert!(register_task(
            &handle.inner,
            TaskKind::Work,
            "test-complete",
            async move {
                completed.fetch_add(1, Ordering::Release);
            },
        ));
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while completed.load(Ordering::Acquire) < (FABRIC_TASK_SLOTS - baseline) as u64 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("registered tasks did not complete");
    assert!(register_task(
        &handle.inner,
        TaskKind::Work,
        "test-reuse",
        async {},
    ));
    handle.shutdown().await;
}

#[tokio::test]
async fn dropping_last_public_handle_releases_owned_tasks() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    let inner = Arc::downgrade(&handle.inner);
    let clone = handle.clone();

    drop(handle);
    assert!(inner.upgrade().is_some());
    drop(clone);

    tokio::time::timeout(Duration::from_secs(1), async {
        while inner.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("owned Fabric tasks retained the runtime after its last public handle");
}

#[tokio::test]
async fn owned_task_panic_lowers_readiness_and_is_reported() {
    const PANIC_SENTINEL: &str = "private-owned-task-panic";
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    assert!(handle.is_ready());
    assert!(register_task(
        &handle.inner,
        TaskKind::Work,
        "test-panic",
        async { panic!("{PANIC_SENTINEL}") },
    ));
    tokio::time::timeout(Duration::from_secs(1), async {
        while handle.task_failures().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("owned task failure was not recorded");
    assert!(!handle.is_ready());
    let failure = &handle.task_failures()[0];
    assert!(failure.contains("Fabric task test-panic"));
    assert!(failure.contains("panicked"));
    assert!(!failure.contains(PANIC_SENTINEL));
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn completed_session_ask_tasks_remove_themselves_from_registry() {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), Arc::new(EchoHandler))
        .await
        .unwrap();
    let session = receiver
        .inner
        .sessions
        .lock()
        .get(&sender.local_id())
        .unwrap()
        .clone();
    tokio::time::timeout(Duration::from_secs(1), async {
        while session.task_count() < 3 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("fixed session tasks did not start");
    let baseline = session.task_count();

    let mut asks = tokio::task::JoinSet::new();
    for _ in 0..200 {
        let handle = sender.clone();
        let peer = receiver.local_id();
        asks.spawn(async move {
            handle
                .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(2))
                .await
        });
    }
    while let Some(result) = asks.join_next().await {
        assert_eq!(result.unwrap(), Ok(Bytes::new()));
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while session.task_count() != baseline {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("completed ask tasks remained in the session owner registry");

    sender.shutdown().await;
    receiver.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replaced_sessions_are_owned_until_their_tasks_are_joined() {
    let left = FabricHandle::local_only(CountingHandler::new()).await;
    let right = FabricHandle::local_only(CountingHandler::new()).await;
    connect_direct(&left, &right).await.unwrap();
    let old_left = Arc::downgrade(left.inner.sessions.lock().get(&right.local_id()).unwrap());
    let old_right = Arc::downgrade(right.inner.sessions.lock().get(&left.local_id()).unwrap());

    connect_direct(&left, &right).await.unwrap();
    left.shutdown().await;
    right.shutdown().await;

    assert!(old_left.upgrade().is_none());
    assert!(old_right.upgrade().is_none());
    assert!(left.inner.retired_sessions.lock().is_empty());
    assert!(right.inner.retired_sessions.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rendered_session_gauge_excludes_closed_sessions_still_in_membership_map() {
    let (left, right) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    assert!(left.render_metrics().contains("kxed_fabric_sessions 1\n"));
    let session = left
        .inner
        .sessions
        .lock()
        .get(&right.local_id())
        .unwrap()
        .clone();
    session.close(CloseReason::Shutdown);
    assert!(left.inner.sessions.lock().contains_key(&right.local_id()));
    assert!(left.render_metrics().contains("kxed_fabric_sessions 0\n"));
    left.shutdown().await;
    right.shutdown().await;
}

#[tokio::test]
async fn connection_count_updates_metrics_and_membership_source() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    handle.set_connection_count(7);
    assert_eq!(handle.connection_count(), 7);
    assert!(handle.render_metrics().contains("kxed_connections 7\n"));
    handle.shutdown().await;
}

struct DeadlineDropFlag(Arc<AtomicBool>);

impl Drop for DeadlineDropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct DeadlinePendingHandler {
    started: Arc<Notify>,
    dropped: Arc<AtomicBool>,
}

impl DeadlinePendingHandler {
    fn new() -> (Arc<Self>, Arc<Notify>, Arc<AtomicBool>) {
        let started = Arc::new(Notify::new());
        let dropped = Arc::new(AtomicBool::new(false));
        (
            Arc::new(Self {
                started: started.clone(),
                dropped: dropped.clone(),
            }),
            started,
            dropped,
        )
    }
}

impl MailboxHandler for DeadlinePendingHandler {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        let started = self.started.clone();
        let dropped = self.dropped.clone();
        Box::pin(async move {
            let _drop = DeadlineDropFlag(dropped);
            started.notify_one();
            std::future::pending().await
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deadline_shutdown_forces_and_joins_inbound_session_tasks() {
    let (handler, started, dropped) = DeadlinePendingHandler::new();
    let (sender, receiver) = tcp_pair(CountingHandler::new(), handler)
        .await
        .expect("direct session");
    let session = Arc::downgrade(
        receiver
            .inner
            .sessions
            .lock()
            .get(&sender.local_id())
            .expect("receiver session"),
    );
    let peer = receiver.local_id();
    let ask_sender = sender.clone();
    let ask = tokio::spawn(async move {
        ask_sender
            .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    tokio::time::timeout(Duration::from_secs(1), started.notified())
        .await
        .expect("remote inbound handler did not start");

    assert!(!receiver.shutdown_by(Instant::now()).await);
    assert!(dropped.load(Ordering::Acquire));
    assert!(!receiver.is_running());
    assert!(receiver.inner.tasks.lock().is_empty());
    assert!(receiver.inner.sessions.lock().is_empty());
    assert!(receiver.inner.retired_sessions.lock().is_empty());
    assert!(session.upgrade().is_none());

    sender.shutdown().await;
    let result = tokio::time::timeout(Duration::from_secs(1), ask)
        .await
        .expect("remote ask caller remained detached")
        .expect("remote ask caller panicked");
    // handler 已经开始执行，shutdown 只能把它终局成 Interrupted，不能伪装成发送前拒绝。
    assert_eq!(result, Err(AskErr::Interrupted));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deadline_shutdown_joins_network_tasks_and_releases_sockets() {
    let (handler, started, dropped) = DeadlinePendingHandler::new();
    let handle = FabricHandle::boot(
        FabricConfig::with_ephemeral_ports().expect("network config"),
        handler,
    )
    .await
    .expect("network fabric");
    let tcp = handle.cluster_advertise().expect("fabric listener");
    let udp = handle.gossip_advertise().expect("gossip listener");
    let asker = handle.clone();
    let ask = tokio::spawn(async move {
        asker
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    tokio::time::timeout(Duration::from_secs(1), started.notified())
        .await
        .expect("local inbound handler did not start");

    assert!(!handle.shutdown_by(Instant::now()).await);
    assert!(dropped.load(Ordering::Acquire));
    assert!(!handle.is_running());
    assert!(handle.inner.tasks.lock().is_empty());
    assert!(handle.inner.sessions.lock().is_empty());
    assert_eq!(
        ask.await.expect("local ask caller panicked"),
        Err(AskErr::Interrupted)
    );

    let rebound_tcp = TcpListener::bind(tcp).await.expect("released TCP listener");
    let rebound_udp = std::net::UdpSocket::bind(udp).expect("released UDP listener");
    drop((rebound_tcp, rebound_udp));
}
