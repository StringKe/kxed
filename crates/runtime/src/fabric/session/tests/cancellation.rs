use super::*;

#[test]
fn remote_ask_registry_is_bounded_until_the_owned_work_is_dropped() {
    let metrics = Arc::new(Metrics::default());
    let registry = Arc::new(RemoteAskRegistry::new(metrics.clone()));
    let mut guards = (1..=crate::fabric::types::ASK_SLOTS as u128)
        .map(|corr| match registry.register(corr) {
            RemoteAskRegistration::Active(guard) => guard,
            _ => panic!("remote Ask registration was rejected"),
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        registry.register(u128::MAX),
        RemoteAskRegistration::Rejected
    ));
    assert!(registry.cancel(1));
    assert!(matches!(
        registry.register(u128::MAX),
        RemoteAskRegistration::Rejected
    ));
    guards.swap_remove(0);
    let replacement = match registry.register(u128::MAX) {
        RemoteAskRegistration::Active(guard) => guard,
        _ => panic!("released remote Ask slot was not reused"),
    };
    assert_eq!(
        metrics.remote_ask_in_flight.load(Ordering::Acquire),
        crate::fabric::types::ASK_SLOTS as u64
    );
    drop(replacement);
}

/// 每条 session 各有一个 registry，但 gauge 是进程级的：它必须是全部 session 在途数之和，一条 session 的登记或结束不能覆盖另一条的计数。
#[test]
fn remote_ask_in_flight_sums_every_session_sharing_the_process_metrics() {
    let metrics = Arc::new(Metrics::default());
    let first = Arc::new(RemoteAskRegistry::new(metrics.clone()));
    let second = Arc::new(RemoteAskRegistry::new(metrics.clone()));
    let active = |registry: &Arc<RemoteAskRegistry>, corr| match registry.register(corr) {
        RemoteAskRegistration::Active(guard) => guard,
        _ => panic!("remote Ask registration was rejected"),
    };
    let first_asks = [active(&first, 1), active(&first, 2)];
    let second_ask = active(&second, 1);
    assert_eq!(metrics.remote_ask_in_flight.load(Ordering::Acquire), 3);
    drop(second_ask);
    assert_eq!(metrics.remote_ask_in_flight.load(Ordering::Acquire), 2);
    drop(first_asks);
    assert_eq!(metrics.remote_ask_in_flight.load(Ordering::Acquire), 0);
}

#[test]
fn cancel_tombstones_are_bounded_and_consumed_by_a_later_request() {
    let metrics = Arc::new(Metrics::default());
    let registry = Arc::new(RemoteAskRegistry::new(metrics.clone()));
    for corr in 1..=crate::fabric::types::ASK_SLOTS as u128 {
        assert!(!registry.cancel(corr));
    }
    assert_eq!(
        registry.state.lock().tombstones.len(),
        crate::fabric::types::ASK_SLOTS
    );
    assert!(!registry.cancel(u128::MAX));
    assert_eq!(
        metrics
            .ask_cancel_tombstone_evictions
            .load(Ordering::Acquire),
        1
    );
    let evicted = {
        let state = registry.state.lock();
        (1..=crate::fabric::types::ASK_SLOTS as u128)
            .find(|corr| !state.tombstones.contains_key(corr))
            .expect("one tombstone was evicted")
    };
    assert_eq!(evicted, 1, "the oldest tombstone is evicted first");
    assert!(matches!(
        registry.register(u128::MAX),
        RemoteAskRegistration::Cancelled
    ));
    assert!(matches!(
        registry.register(evicted),
        RemoteAskRegistration::Active(_)
    ));
}

#[test]
fn late_cancel_for_a_finished_ask_leaves_no_tombstone() {
    let metrics = Arc::new(Metrics::default());
    let registry = Arc::new(RemoteAskRegistry::new(metrics.clone()));
    for corr in 1..=crate::fabric::types::ASK_SLOTS as u128 {
        match registry.register(corr) {
            RemoteAskRegistration::Active(guard) => drop(guard),
            _ => panic!("remote Ask registration was rejected"),
        }
        assert!(!registry.cancel(corr));
    }
    assert!(registry.state.lock().tombstones.is_empty());
    assert_eq!(
        metrics
            .ask_cancel_tombstone_evictions
            .load(Ordering::Acquire),
        0
    );
}

#[test]
fn late_cancel_for_an_ask_rejected_at_capacity_leaves_no_tombstone() {
    let metrics = Arc::new(Metrics::default());
    let registry = Arc::new(RemoteAskRegistry::new(metrics.clone()));
    let _guards = (1..=crate::fabric::types::ASK_SLOTS as u128)
        .map(|corr| match registry.register(corr) {
            RemoteAskRegistration::Active(guard) => guard,
            _ => panic!("remote Ask registration was rejected"),
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        registry.register(u128::MAX),
        RemoteAskRegistration::Rejected
    ));
    assert!(!registry.cancel(u128::MAX));
    assert!(registry.state.lock().tombstones.is_empty());
}

struct CountAskHandler(AtomicU64);

impl MailboxHandler for CountAskHandler {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.0.fetch_add(1, Ordering::Release);
        Box::pin(async { Ok(Bytes::new()) })
    }
}

#[tokio::test]
async fn cancel_frame_before_request_frame_prevents_handler_execution() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let handler = Arc::new(CountAskHandler(AtomicU64::new(0)));
    let ask_handlers = Arc::new(Semaphore::new(crate::fabric::types::ASK_SLOTS));
    let (mut input, output) = sealed_pipe(BATCH_BYTES);
    let reader_session = session.clone();
    let reader_handler = handler.clone();
    let reader_permits = ask_handlers.clone();
    let task = tokio::spawn(async move {
        reader(reader_session, output, reader_handler, reader_permits).await;
    });
    let corr = 77;
    let cancel = encode(&Frame::CancelAsk { corr });
    let ask = encode(&Frame::Ask(
        EnvelopeParts::plain(Envelope {
            id: corr,
            corr,
            kind: 40,
            dest: crate::fabric::types::Dest::Node(NodeId(1)),
            payload: Bytes::new(),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        })
        .unwrap(),
    ));
    input.write_contiguous(&cancel).await.unwrap();
    input.write_contiguous(&ask).await.unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while session.credit_return.pending() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled request was not consumed");
    assert_eq!(handler.0.load(Ordering::Acquire), 0);
    assert_eq!(
        ask_handlers.available_permits(),
        crate::fabric::types::ASK_SLOTS
    );
    assert_eq!(
        session.metrics.ask_cancel_unknown.load(Ordering::Acquire),
        1
    );
    assert!(session.remote_asks.state.lock().tombstones.is_empty());
    drop(input);
    task.await.unwrap();
    session.shutdown().await;
}
