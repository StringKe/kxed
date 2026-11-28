use super::*;

#[derive(Default)]
struct RecordIds(parking_lot::Mutex<Vec<u128>>);

impl MailboxHandler for RecordIds {
    fn on_tell(&self, env: Envelope) {
        self.0.lock().push(env.id);
    }
    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        self.0.lock().push(env.id);
        Box::pin(async move { Ok(env.payload) })
    }
}

/// AckTable 按 `(peer, id)` 键控，同一 handle 分配出重复 id 会互相覆盖 ack 槽。
#[tokio::test]
async fn tell_and_ask_allocate_distinct_nonzero_envelope_ids() {
    let recorder = Arc::new(RecordIds::default());
    let h = FabricHandle::local_only(recorder.clone()).await;
    let clone = h.clone();
    for round in 0..8 {
        let sender = if round % 2 == 0 { &h } else { &clone };
        sender.tell(Dest::Local, 40, small()).unwrap();
        sender
            .ask(Dest::Local, 40, small(), Duration::from_secs(1))
            .await
            .unwrap();
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while recorder.0.lock().len() < 16 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("every tell and ask reaches the handler");
    let ids = recorder.0.lock().clone();
    let distinct: std::collections::HashSet<_> = ids.iter().copied().collect();
    assert_eq!(distinct.len(), ids.len(), "duplicate envelope ids: {ids:?}");
    assert!(
        !ids.contains(&0),
        "the wire codec rejects envelope id 0: {ids:?}"
    );
}

#[test]
fn node_id_hex() {
    let n = NodeId(0xabc);
    assert_eq!(NodeId::from_hex(&n.hex()), Some(n));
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
