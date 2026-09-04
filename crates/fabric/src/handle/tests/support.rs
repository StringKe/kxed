#[test]
fn busy_ratio_warning_uses_a_strict_ten_percent_threshold() {
    assert!(!busy_ratio_exceeds_threshold(0, 0));
    assert!(!busy_ratio_exceeds_threshold(90, 10));
    assert!(busy_ratio_exceeds_threshold(89, 11));
    assert!(busy_ratio_exceeds_threshold(u64::MAX, u64::MAX));
}

async fn connect_direct(left: &FabricHandle, right: &FabricHandle) -> std::io::Result<()> {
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

async fn local_with_capabilities(
    capabilities: NodeCapabilities,
    handler: Arc<dyn MailboxHandler>,
) -> FabricHandle {
    let mut config = FabricConfig::with_ephemeral_ports().expect("capabilities config");
    config.capabilities = capabilities;
    boot_inner(config, handler, false, Arc::new(|| true))
        .await
        .expect("capability fabric")
}

fn live_peer(id: u128, generation: u64, capabilities: NodeCapabilities) -> LivePeer {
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
        placement_view: None,
    }
}

fn update_test_members(handle: &FabricHandle, peers: &[LivePeer]) {
    update_members(
        handle,
        &LivePeerSnapshot {
            peers: peers.to_vec(),
            observed_nodes: peers.len() + 1,
            auth_rejects: 0,
        },
    );
}
