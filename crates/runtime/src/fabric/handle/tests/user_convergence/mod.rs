use super::*;

mod push;

/// owner 按到达顺序先执行同一 session 上更早的 tell 才处理这次 ask：回复到达时，source 此前发往 owner 的投递都已落地，之后再断言计数不会漏掉迟到的重复投递。
pub(super) async fn delivered_before_reply(source: &FabricHandle, owner: &FabricHandle) {
    let marker = Bytes::from_static(b"marker");
    let reply = source
        .ask(
            Dest::Node(owner.local_id()),
            40,
            marker.clone(),
            kxed_core::testing::UNTESTED_DEADLINE,
        )
        .await;
    assert_eq!(reply, Ok(marker));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn empty_presence_uses_each_live_peer_once_during_convergence() {
    let owner_handler = CountingHandler::new();
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let owner = FabricHandle::local_only(owner_handler.clone()).await;
    connect_direct(&source, &owner).await.unwrap();
    update_test_members(
        &source,
        &[live_peer(
            owner.local_id().0,
            owner.local_generation(),
            ProcessCapabilities::ALL,
        )],
    );

    let uid = Uid(Bytes::from_static(b"converging-owner"));
    owner
        .presence()
        .put(uid.clone(), owner.local_id(), owner.local_generation(), 1)
        .unwrap();
    assert!(source.presence().owners(&uid).is_empty());
    let local_attempts = Arc::new(AtomicU64::new(0));
    let attempts = local_attempts.clone();
    source
        .set_local_push(move |_, _, _, _| {
            attempts.fetch_add(1, Ordering::Relaxed);
            Err(Reject::NoRoute)
        })
        .unwrap();

    assert_eq!(
        source.tell(
            Dest::User(uid.clone()),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::from_static(b"before-put"),
        ),
        Ok(())
    );
    wait_for_tells(&owner_handler, 1).await;
    assert_eq!(
        source
            .tell_acked(
                Dest::User(uid.clone()),
                crate::fabric::types::KIND_CONNECTION_PUSH,
                Bytes::from_static(b"before-put-acked"),
                Duration::from_secs(1),
            )
            .await,
        Ok(())
    );
    wait_for_tells(&owner_handler, 2).await;
    assert_eq!(local_attempts.load(Ordering::Relaxed), 2);

    source
        .presence()
        .put(uid.clone(), owner.local_id(), owner.local_generation(), 1)
        .unwrap();
    assert_eq!(
        source.tell(
            Dest::User(uid),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::from_static(b"after-put"),
        ),
        Ok(())
    );
    delivered_before_reply(&source, &owner).await;
    assert_eq!(owner_handler.tells.load(Ordering::Relaxed), 3);
    assert_eq!(local_attempts.load(Ordering::Relaxed), 2);

    source.shutdown().await;
    owner.shutdown().await;
}

#[tokio::test]
async fn empty_presence_without_a_local_or_live_peer_path_is_no_route() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let local_attempts = Arc::new(AtomicU64::new(0));
    let attempts = local_attempts.clone();
    source
        .set_local_push(move |_, _, _, _| {
            attempts.fetch_add(1, Ordering::Relaxed);
            Err(Reject::NoRoute)
        })
        .unwrap();
    let uid = Uid(Bytes::from_static(b"offline"));

    assert_eq!(
        source.tell(
            Dest::User(uid.clone()),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::new(),
        ),
        Err(Reject::NoRoute)
    );
    assert_eq!(
        source
            .tell_acked(
                Dest::User(uid),
                crate::fabric::types::KIND_CONNECTION_PUSH,
                Bytes::new(),
                Duration::from_millis(20),
            )
            .await,
        Err(AckError::NoRoute)
    );
    assert_eq!(local_attempts.load(Ordering::Relaxed), 2);
    assert!(
        source
            .render_metrics()
            .contains("kxed_fabric_tell_reject_total{reason=\"no_route\"} 2")
    );
    source.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn convergence_fallback_aggregates_busy_before_peer_dead() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let blocked = FabricHandle::local_only(CountingHandler::new()).await;
    connect_direct(&source, &blocked).await.unwrap();
    let blocked_id = blocked.local_id();
    let missing = live_peer(u128::MAX, 1, ProcessCapabilities::ALL);
    update_test_members(
        &source,
        &[
            live_peer(
                blocked_id.0,
                blocked.local_generation(),
                ProcessCapabilities::ALL,
            ),
            missing.clone(),
        ],
    );
    source
        .set_local_push(|_, _, _, _| Err(Reject::NoRoute))
        .unwrap();
    blocked.pause_all_peers(true);
    for _ in 0..=crate::fabric::types::INITIAL_CREDIT {
        let result = source.tell(Dest::Node(blocked_id), 30, Bytes::new());
        if result == Err(Reject::Busy) {
            break;
        }
    }
    assert_eq!(source.outbound_credit(blocked_id), 0);

    let uid = Uid(Bytes::from_static(b"fallback-errors"));
    assert_eq!(
        source.tell(
            Dest::User(uid.clone()),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::new(),
        ),
        Err(Reject::Busy)
    );
    assert_eq!(
        source
            .tell_acked(
                Dest::User(uid.clone()),
                crate::fabric::types::KIND_CONNECTION_PUSH,
                Bytes::new(),
                Duration::from_millis(20),
            )
            .await,
        Err(AckError::Busy)
    );

    update_test_members(&source, std::slice::from_ref(&missing));
    assert_eq!(
        source.tell(
            Dest::User(uid.clone()),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::new(),
        ),
        Err(Reject::PeerDead)
    );
    assert_eq!(
        source
            .tell_acked(
                Dest::User(uid),
                crate::fabric::types::KIND_CONNECTION_PUSH,
                Bytes::new(),
                Duration::from_millis(20),
            )
            .await,
        Err(AckError::PeerDead)
    );
    assert_eq!(source.metrics().ack_in_flight.load(Ordering::Relaxed), 0);

    blocked.pause_all_peers(false);
    source.shutdown().await;
    blocked.shutdown().await;
}

struct NotOwner;

impl MailboxHandler for NotOwner {
    fn admit(&self, _mode: InboundMode, _env: &Envelope) -> Result<(), Reject> {
        Err(Reject::NoRoute)
    }

    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(envelope.payload) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn convergence_acked_owner_success_wins_over_non_owner_no_route() {
    let owner_handler = CountingHandler::new();
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let owner = FabricHandle::local_only(owner_handler.clone()).await;
    let stranger = FabricHandle::local_only(Arc::new(NotOwner)).await;
    connect_direct(&source, &owner).await.unwrap();
    connect_direct(&source, &stranger).await.unwrap();
    update_test_members(
        &source,
        &[
            live_peer(
                owner.local_id().0,
                owner.local_generation(),
                ProcessCapabilities::ALL,
            ),
            live_peer(
                stranger.local_id().0,
                stranger.local_generation(),
                ProcessCapabilities::ALL,
            ),
        ],
    );
    source
        .set_local_push(|_, _, _, _| Err(Reject::NoRoute))
        .unwrap();

    let uid = Uid(Bytes::from_static(b"mixed-convergence"));
    assert_eq!(
        source
            .tell_acked(
                Dest::User(uid),
                crate::fabric::types::KIND_CONNECTION_PUSH,
                Bytes::from_static(b"once"),
                Duration::from_secs(1),
            )
            .await,
        Ok(()),
        "owner 已 ack，非 owner 的 NoRoute 不能让调用方按未送达重发"
    );
    wait_for_tells(&owner_handler, 1).await;
    assert_eq!(source.metrics().ack_in_flight.load(Ordering::Relaxed), 0);

    source.shutdown().await;
    owner.shutdown().await;
    stranger.shutdown().await;
}

/// 没有 canonical route 时扇出从 1 帧变 N-1 帧，只有计数器能让这个放大窗口在运行期可见，否则按 1 帧/推送做的容量规划会低估。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn convergence_fallback_is_observable() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let owner = FabricHandle::local_only(CountingHandler::new()).await;
    connect_direct(&source, &owner).await.unwrap();
    update_test_members(
        &source,
        &[live_peer(
            owner.local_id().0,
            owner.local_generation(),
            ProcessCapabilities::ALL,
        )],
    );
    let uid = Uid(Bytes::from_static(b"observable-convergence"));
    assert_eq!(
        source.tell(
            Dest::User(uid.clone()),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::from_static(b"no-route"),
        ),
        Ok(())
    );
    assert_eq!(
        source
            .metrics()
            .user_convergence_fanout
            .load(Ordering::Relaxed),
        1
    );

    source
        .presence()
        .put(uid.clone(), owner.local_id(), owner.local_generation(), 1)
        .unwrap();
    assert_eq!(
        source.tell(
            Dest::User(uid),
            crate::fabric::types::KIND_CONNECTION_PUSH,
            Bytes::from_static(b"routed"),
        ),
        Ok(())
    );
    assert_eq!(
        source
            .metrics()
            .user_convergence_fanout
            .load(Ordering::Relaxed),
        1,
        "有 canonical route 后走单跳直投，不走收敛扇出"
    );
    source.shutdown().await;
    owner.shutdown().await;
}
