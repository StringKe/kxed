use super::*;
use tokio::io::AsyncWriteExt;

fn member_of(handle: &FabricHandle) -> LivePeer {
    let mut peer = live_peer(0, handle.inner.generation, handle.inner.capabilities);
    peer.id = handle.local_id();
    peer
}

#[derive(Default)]
struct PanickingAdmission {
    told: AtomicU64,
}

impl MailboxHandler for PanickingAdmission {
    fn admit(&self, _mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if envelope.kind == 41 {
            panic!("intentional admission panic");
        }
        Ok(())
    }

    fn on_tell(&self, _envelope: Envelope) {
        self.told.fetch_add(1, Ordering::SeqCst);
    }

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Ok(Bytes::new()) })
    }
}

/// 本机投递的 admission panic 与远端入站一样只丢这一帧，不传到发送方。
#[tokio::test]
async fn a_local_admission_panic_is_contained_like_a_remote_one() {
    let handler = Arc::new(PanickingAdmission::default());
    let handle = FabricHandle::local_only(handler.clone()).await;
    assert_eq!(
        handle.tell(Dest::Local, 41, Bytes::new()),
        Err(Reject::NoRoute)
    );
    assert_eq!(
        handle
            .ask(Dest::Local, 41, Bytes::new(), Duration::from_secs(1))
            .await,
        Err(AskError::Handler(Bytes::from_static(HANDLER_PANIC_PAYLOAD)))
    );
    assert_eq!(
        handle
            .metrics()
            .inbound_drop_count(crate::fabric::metrics::InboundDrop::Panic),
        2
    );
    handle.tell(Dest::Local, 40, Bytes::new()).unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while handler.told.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("a later Tell was not delivered");
    handle.shutdown().await;
}

/// 已进入停机的节点拒绝回送 ADMITTED：安装阶段直接拒绝，对端装上的 session 只剩 EOF。
#[tokio::test]
async fn a_node_that_began_shutdown_refuses_admission() {
    let handle = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    let peer = FabricHandle::local_only(CountingHandler::new()).await;
    update_test_members(&handle, &[member_of(&peer)]);
    let hello = local_hello(&peer.inner);
    assert!(session_admissible(&handle.inner, hello));

    handle.begin_shutdown();
    assert!(!session_admissible(&handle.inner, hello));
    handle.shutdown().await;
    peer.shutdown().await;
}

/// 同代 session 仍打开时重拨的对端被拒，而不是先确认、再在安装阶段按重复会话丢弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_duplicate_of_an_open_session_is_refused_until_it_closes() {
    let (holder, peer) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    update_test_members(&holder, &[member_of(&peer)]);
    let hello = local_hello(&peer.inner);
    assert!(!session_admissible(&holder.inner, hello));

    current_session(&holder, peer.local_id())
        .expect("open session")
        .close(CloseReason::Shutdown);
    assert!(session_admissible(&holder.inner, hello));
    holder.shutdown().await;
    peer.shutdown().await;
}

/// 其他 Hello 版本在 magic 与 version 读到后立即判定，单独计数，不混进通用握手失败；
/// 对端版本的 Hello 更长时也不会拖到 2 秒握手超时。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_inbound_hello_from_another_version_is_counted_separately() {
    let handle = FabricHandle::boot(
        FabricSettings::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let mut stream = TcpStream::connect(handle.cluster_advertise().unwrap())
        .await
        .unwrap();
    stream
        .write_all(&[b'K', b'X', b'E', b'N', crate::fabric::HELLO_VERSION + 1])
        .await
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while !handle
            .render_metrics()
            .contains("kxed_fabric_hello_version_mismatch_total 1")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a Hello version mismatch was not counted");
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_accept_handshake_failure_total 0")
    );
    drop(stream);
    handle.shutdown().await;
}

/// gossip 层丢弃的其他版本 datagram 按快照差值并入同一指标，同一累计数重复观察不重复计。
#[tokio::test]
async fn gossip_from_another_version_is_counted_as_a_hello_mismatch() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    for total in [3, 3, 5] {
        update_members(
            &handle,
            &LivePeerSnapshot {
                peers: Vec::new(),
                observed_nodes: 1,
                gossip_stats: Some(crate::fabric::membership::GossipMetricsSnapshot {
                    auth_rejects: 0,
                    version_mismatches: total,
                    gossip_accepts: [0; 2],
                }),
            },
        );
    }
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_hello_version_mismatch_total 5")
    );
    handle.shutdown().await;
}
