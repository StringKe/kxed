use super::*;

pub(super) async fn connect_direct(
    left: &FabricHandle,
    right: &FabricHandle,
) -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let right_inner = right.inner.clone();
    let accept = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let remote = exchange_hello(
            &mut stream,
            local_hello(&right_inner),
            right_inner.auth_key.as_ref(),
            HandshakeRole::Responder,
        )
        .await?;
        let session = Session::start(
            remote,
            stream,
            right_inner.handler.clone(),
            session_accepting(&right_inner),
            right_inner.inbound.clone(),
            right_inner.asks.clone(),
            right_inner.acks.clone(),
            right_inner.metrics.clone(),
            right_inner.ask_handlers.clone(),
            session_failure_hook(&right_inner),
        );
        install_direct_session(&right_inner, session);
        Ok::<_, std::io::Error>(())
    });
    let mut stream = TcpStream::connect(address).await?;
    let remote = exchange_hello(
        &mut stream,
        local_hello(&left.inner),
        left.inner.auth_key.as_ref(),
        HandshakeRole::Initiator,
    )
    .await?;
    let session = Session::start(
        remote,
        stream,
        left.inner.handler.clone(),
        session_accepting(&left.inner),
        left.inner.inbound.clone(),
        left.inner.asks.clone(),
        left.inner.acks.clone(),
        left.inner.metrics.clone(),
        left.inner.ask_handlers.clone(),
        session_failure_hook(&left.inner),
    );
    install_direct_session(&left.inner, session);
    accept.await.expect("direct mesh accept task")?;
    wait_credit(left, right.local_id()).await;
    wait_credit(right, left.local_id()).await;
    Ok(())
}

pub(super) async fn local_with_capabilities(
    capabilities: NodeCapabilities,
    handler: Arc<dyn MailboxHandler>,
) -> FabricHandle {
    let mut config = FabricConfig::with_ephemeral_ports().expect("capabilities config");
    config.capabilities = capabilities;
    boot_inner(config, handler, false, Arc::new(|| true))
        .await
        .expect("capability fabric")
}

pub(super) fn live_peer(id: u128, generation: u64, capabilities: NodeCapabilities) -> LivePeer {
    LivePeer {
        id: NodeId(id),
        generation,
        gossip_addr: "127.0.0.1:1".parse().unwrap(),
        fabric_addr: "127.0.0.1:2".parse().unwrap(),
        capabilities,
        accepting: true,
        task_gates: TaskAdmissionGates::OPEN,
        queue_depth: id as u32,
        conn_count: id as u64,
        resident_hosting: true,
        work_intake: true,
        placement_view: None,
        placement_silent: Vec::new(),
    }
}

pub(super) fn reporting(peer: &LivePeer, silent: &[NodeId]) -> LivePeer {
    LivePeer {
        placement_silent: silent.to_vec(),
        ..peer.clone()
    }
}

pub(super) fn update_test_members(handle: &FabricHandle, peers: &[LivePeer]) {
    update_members(
        handle,
        &LivePeerSnapshot {
            peers: peers.to_vec(),
            observed_nodes: peers.len() + 1,
            auth_rejects: 0,
        },
    );
}

pub(super) fn controlled_config(node: u128, cluster: &str) -> FabricConfig {
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.node_id = NodeId(node);
    config.generation = 1;
    config.cluster_id = cluster.to_string();
    config
}

pub(super) async fn boot_controlled_pair(cluster: &str) -> (FabricHandle, FabricHandle) {
    let larger = FabricHandle::boot(controlled_config(200, cluster), CountingHandler::new())
        .await
        .unwrap();
    let mut smaller_config = controlled_config(100, cluster);
    smaller_config.seeds = vec![larger.gossip_advertise().unwrap().to_string()];
    smaller_config.placement_quorum = 2;
    let smaller = FabricHandle::boot(smaller_config, CountingHandler::new())
        .await
        .unwrap();
    wait_for_pair(&smaller, &larger).await;
    (smaller, larger)
}

pub(super) async fn wait_for_pair(smaller: &FabricHandle, larger: &FabricHandle) {
    let expected = vec![smaller.local_id(), larger.local_id()];
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if smaller.live_nodes() == expected
                && larger.live_nodes() == expected
                && smaller.session_count() == 1
                && larger.session_count() == 1
                && smaller.outbound_credit(larger.local_id()) > 0
                && larger.outbound_credit(smaller.local_id()) > 0
                && smaller.peer_accepting(larger.local_id())
                && larger.peer_accepting(smaller.local_id())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("controlled Fabric pair did not converge");
}

pub(super) fn current_session(handle: &FabricHandle, peer: NodeId) -> Option<Arc<Session>> {
    handle.inner.sessions.lock().get(&peer).cloned()
}

pub(super) async fn wait_for_tells(handler: &CountingHandler, expected: u64) {
    tokio::time::timeout(Duration::from_secs(1), async {
        while handler.tells.load(Ordering::Relaxed) < expected {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("remote User delivery");
}
