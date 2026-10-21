use super::*;
use crate::handle::delivery::user_fanout::ACKED_IN_FLIGHT;
use crate::UserPushError;

async fn push(source: &FabricHandle, uid: &'static str) -> Result<(), UserPushError> {
    source
        .push_user(
            Uid(Bytes::from_static(uid.as_bytes())),
            KIND_CONNECTION_PUSH,
            [0; 16],
            Bytes::from_static(b"push"),
        )
        .await
}

/// source 连上 `peers`，全部作为活成员登记，本机没有该 uid 的连接。
async fn source_with_peers(peers: &[&FabricHandle]) -> FabricHandle {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let mut members = Vec::new();
    for peer in peers {
        connect_direct(&source, peer).await.unwrap();
        members.push(live_peer(
            peer.local_id().0,
            peer.local_generation(),
            ProcessCapabilities::ALL,
        ));
    }
    update_test_members(&source, &members);
    source
        .set_local_push(|_, _, _, _| Err(Reject::NoRoute))
        .unwrap();
    source
}

/// 一个非 owner 信用耗尽回 Busy，不能盖过 owner 的成功：报错会让调用方重发，owner 收到两次。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn convergence_push_succeeds_once_when_a_non_owner_is_busy() {
    let owner_handler = CountingHandler::new();
    let owner = FabricHandle::local_only(owner_handler.clone()).await;
    let blocked = FabricHandle::local_only(Arc::new(NotOwner)).await;
    let source = source_with_peers(&[&owner, &blocked]).await;
    blocked.pause_all_peers(true);
    for _ in 0..=crate::types::INITIAL_CREDIT {
        if source.tell(Dest::Node(blocked.local_id()), 30, Bytes::new()) == Err(Reject::Busy) {
            break;
        }
    }
    assert_eq!(source.outbound_credit(blocked.local_id()), 0);

    assert_eq!(push(&source, "busy-stranger").await, Ok(()));
    wait_for_tells(&owner_handler, 1).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(owner_handler.tells.load(Ordering::Relaxed), 1);

    blocked.pause_all_peers(false);
    source.shutdown().await;
    owner.shutdown().await;
    blocked.shutdown().await;
}

/// 全部候选都确认不持有该 uid 才是 NoRoute；单进程没有候选时同样是 NoRoute。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn convergence_push_without_owner_returns_no_route() {
    let stranger = FabricHandle::local_only(Arc::new(NotOwner)).await;
    let source = source_with_peers(&[&stranger]).await;
    assert_eq!(
        push(&source, "nobody").await,
        Err(UserPushError::Rejected(Reject::NoRoute))
    );
    let alone = FabricHandle::local_only(CountingHandler::new()).await;
    alone
        .set_local_push(|_, _, _, _| Err(Reject::NoRoute))
        .unwrap();
    assert_eq!(
        push(&alone, "nobody").await,
        Err(UserPushError::Rejected(Reject::NoRoute))
    );
    source.shutdown().await;
    stranger.shutdown().await;
    alone.shutdown().await;
}

/// admission 停住直到发送端放行，ack 回不来：push 只能报可能已送达。
struct StalledAdmit(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl MailboxHandler for StalledAdmit {
    fn admit(&self, _mode: InboundMode, _env: &Envelope) -> Result<(), Reject> {
        tokio::task::block_in_place(|| {
            let _ = self.0.lock().expect("release receiver").recv();
        });
        Ok(())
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
async fn convergence_ack_timeout_is_unconfirmed() {
    let (release, receiver) = std::sync::mpsc::channel();
    let stalled = StalledAdmit(std::sync::Mutex::new(receiver));
    let owner = FabricHandle::local_only(Arc::new(stalled)).await;
    let source = source_with_peers(&[&owner]).await;
    assert_eq!(
        push(&source, "slow-owner").await,
        Err(UserPushError::Unconfirmed)
    );
    drop(release);
    source.shutdown().await;
    owner.shutdown().await;
}

/// acked 在途额度满是本机背压，不是用户不在：报 NoRoute 会让调用方丢掉在线用户的推送。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acked_quota_full_is_busy_not_no_route() {
    let owner_handler = CountingHandler::new();
    let owner = FabricHandle::local_only(owner_handler.clone()).await;
    let source = source_with_peers(&[&owner]).await;
    let held: Vec<_> = (0..ACKED_IN_FLIGHT)
        .map(|_| source.inner.user_fanout.try_acked().unwrap())
        .collect();
    assert_eq!(
        push(&source, "quota").await,
        Err(UserPushError::Rejected(Reject::Busy))
    );
    drop(held);
    assert_eq!(push(&source, "quota").await, Ok(()));
    source.shutdown().await;
    owner.shutdown().await;
}

/// 有成员但没有可投递候选（能力不符、session 未建好）时 owner 只是暂时不可达。
#[tokio::test]
async fn members_without_a_delivery_candidate_are_busy() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    update_test_members(&source, &[live_peer(7, 1, ProcessCapabilities::empty())]);
    source
        .set_local_push(|_, _, _, _| Err(Reject::NoRoute))
        .unwrap();
    assert_eq!(
        push(&source, "unreachable").await,
        Err(UserPushError::Rejected(Reject::Busy))
    );
    source.shutdown().await;
}

/// 已知 owner 时只入队不等 ack：owner 停住也不拖住调用方。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_known_owner_is_only_enqueued() {
    let (release, receiver) = std::sync::mpsc::channel();
    let stalled = StalledAdmit(std::sync::Mutex::new(receiver));
    let owner = FabricHandle::local_only(Arc::new(stalled)).await;
    let source = source_with_peers(&[&owner]).await;
    let uid = Uid(Bytes::from_static(b"routed"));
    source
        .presence()
        .put(uid, owner.local_id(), owner.local_generation(), 1)
        .unwrap();
    let pushed = tokio::time::timeout(Duration::from_millis(500), push(&source, "routed")).await;
    assert_eq!(pushed, Ok(Ok(())));
    drop(release);
    source.shutdown().await;
    owner.shutdown().await;
}
