fn controlled_config(node: u128, cluster: &str) -> FabricConfig {
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.node_id = NodeId(node);
    config.generation = 1;
    config.cluster_id = cluster.to_string();
    config
}

async fn boot_controlled_pair(cluster: &str) -> (FabricHandle, FabricHandle) {
    let larger = FabricHandle::boot(controlled_config(200, cluster), CountingHandler::new())
        .await
        .unwrap();
    let mut smaller_config = controlled_config(100, cluster);
    smaller_config.seeds = vec![larger.gossip_advertise().unwrap().to_string()];
    let smaller = FabricHandle::boot(smaller_config, CountingHandler::new())
        .await
        .unwrap();
    wait_for_pair(&smaller, &larger).await;
    (smaller, larger)
}

async fn wait_for_pair(smaller: &FabricHandle, larger: &FabricHandle) {
    let expected = vec![smaller.local_id(), larger.local_id()];
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if smaller.live_nodes() == expected
                && larger.live_nodes() == expected
                && smaller.session_count() == 1
                && larger.session_count() == 1
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("controlled Fabric pair did not converge");
}

fn current_session(handle: &FabricHandle, peer: NodeId) -> Option<Arc<Session>> {
    handle.inner.sessions.lock().get(&peer).cloned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smaller_node_dials_and_larger_node_only_accepts_one_session() {
    let (smaller, larger) = boot_controlled_pair("mesh-direction-contract").await;
    tokio::time::sleep(Duration::from_millis(250)).await;

    assert!(smaller.local_id() < larger.local_id());
    assert!(smaller.inner.dial_attempts.load(Ordering::Relaxed) > 0);
    assert_eq!(larger.inner.dial_attempts.load(Ordering::Relaxed), 0);
    assert_eq!(
        smaller.inner.accepted_connections.load(Ordering::Relaxed),
        0
    );
    assert!(larger.inner.accepted_connections.load(Ordering::Relaxed) > 0);
    assert_eq!(smaller.session_count(), 1);
    assert_eq!(larger.session_count(), 1);
    assert_eq!(smaller.inner.sessions.lock().len(), 1);
    assert_eq!(larger.inner.sessions.lock().len(), 1);

    smaller.shutdown().await;
    larger.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tcp_eof_replaces_only_the_session_while_membership_stays_live() {
    let (smaller, larger) = boot_controlled_pair("mesh-eof-contract").await;
    let expected = vec![smaller.local_id(), larger.local_id()];
    let old_smaller = current_session(&smaller, larger.local_id()).unwrap();
    let old_larger = current_session(&larger, smaller.local_id()).unwrap();
    let initial_dials = smaller.inner.dial_attempts.load(Ordering::Relaxed);

    old_larger.close();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !old_smaller.is_closed() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("peer did not observe TCP EOF");
    assert_eq!(smaller.live_nodes(), expected);
    assert_eq!(larger.live_nodes(), expected);

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            assert_eq!(smaller.live_nodes(), expected);
            assert_eq!(larger.live_nodes(), expected);
            if let (Some(smaller_new), Some(larger_new)) = (
                current_session(&smaller, larger.local_id()),
                current_session(&larger, smaller.local_id()),
            ) {
                if !smaller_new.is_closed()
                    && !larger_new.is_closed()
                    && !Arc::ptr_eq(&smaller_new, &old_smaller)
                    && !Arc::ptr_eq(&larger_new, &old_larger)
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("live peer session was not reconnected");

    assert!(smaller.inner.dial_attempts.load(Ordering::Relaxed) > initial_dials);
    assert_eq!(larger.inner.dial_attempts.load(Ordering::Relaxed), 0);
    assert_eq!(smaller.session_count(), 1);
    assert_eq!(larger.session_count(), 1);

    smaller.shutdown().await;
    larger.shutdown().await;
}
