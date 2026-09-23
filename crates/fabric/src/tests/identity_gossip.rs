use super::*;

struct DropOldest;

impl MailboxHandler for DropOldest {
    fn on_tell(&self, _env: Envelope) {}
    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async move { Ok(env.payload) })
    }
}

#[tokio::test]
async fn envelope_id_unique() {
    let h = FabricHandle::local_only(Arc::new(DropOldest)).await;
    h.tell_env(Envelope {
        id: 1,
        corr: 0,
        kind: 40,
        dest: Dest::Local,
        payload: small(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
    })
    .unwrap();
}

#[test]
fn node_id_hex() {
    let n = NodeId(0xabc);
    assert_eq!(NodeId::from_hex(&n.hex()), Some(n));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_node_gossip_session() {
    use crate::config::FabricConfig;
    let ha = CountingHandler::new();
    let hb = CountingHandler::new();
    let ca = FabricConfig::with_ephemeral_ports().unwrap();
    let a = FabricHandle::boot(ca, ha).await.expect("boot a");
    let g = a.gossip_advertise().expect("gossip a");
    let fab = a.cluster_advertise().expect("fab a");
    let mut cb = FabricConfig::with_ephemeral_ports().unwrap();
    cb.seeds = vec![g.to_string()];
    cb.placement_quorum = 2;
    let b = FabricHandle::boot(cb, hb).await.expect("boot b");
    let mut ok = false;
    for _ in 0..50 {
        if a.session_count() == 1 && b.session_count() == 1 {
            ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        ok,
        "sessions a={} b={} seed={g} fab={fab}",
        a.session_count(),
        b.session_count()
    );
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clone_drop_keeps_sessions() {
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    {
        let _clone = a.clone();
    }
    assert_eq!(a.session_count(), 1);
    assert_eq!(b.session_count(), 1);
    a.tell(Dest::Node(b.local_id()), 40, small()).unwrap();
    a.shutdown().await;
    b.shutdown().await;
}
