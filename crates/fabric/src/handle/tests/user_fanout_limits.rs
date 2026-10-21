use super::*;
use crate::handle::delivery::user_fanout::{ACKED_IN_FLIGHT, FANOUT_BURST};

async fn source_with_owner_peer(handler: Arc<dyn MailboxHandler>) -> (FabricHandle, FabricHandle) {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let owner = FabricHandle::local_only(handler).await;
    connect_direct(&source, &owner).await.unwrap();
    update_test_members(
        &source,
        &[live_peer(
            owner.local_id().0,
            owner.local_generation(),
            ProcessCapabilities::ALL,
        )],
    );
    source
        .set_local_push(|_, _, _, _| Err(Reject::NoRoute))
        .unwrap();
    (source, owner)
}

/// 离线用户的推送是稳态：同一 uid 在窗口内的收敛扇出次数有上限。超出后没有否定确认，
/// 只能报 Busy：未 ack 的扇出不知道 owner 是否收下，不能让调用方当成用户不在。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_offline_uid_cannot_fan_out_every_push() {
    let owner_handler = CountingHandler::new();
    let (source, owner) = source_with_owner_peer(owner_handler.clone()).await;
    let offline = Uid(Bytes::from_static(b"offline-flood"));
    let push = |uid: &Uid| {
        source.tell(
            Dest::User(uid.clone()),
            crate::types::KIND_CONNECTION_PUSH,
            Bytes::new(),
        )
    };
    for _ in 0..FANOUT_BURST {
        assert_eq!(push(&offline), Ok(()));
    }
    for _ in 0..3 {
        assert_eq!(push(&offline), Err(Reject::Busy));
    }
    wait_for_tells(&owner_handler, u64::from(FANOUT_BURST)).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(
        owner_handler.tells.load(Ordering::Relaxed),
        u64::from(FANOUT_BURST)
    );
    let metrics = source.metrics();
    assert_eq!(
        metrics.user_convergence_fanout.load(Ordering::Relaxed),
        u64::from(FANOUT_BURST)
    );
    assert_eq!(
        metrics
            .user_convergence_suppressions
            .load(Ordering::Relaxed),
        3
    );
    assert_eq!(
        push(&Uid(Bytes::from_static(b"just-bound"))),
        Ok(()),
        "限额按 uid 计，别的 uid 的 bind 窗口不受影响"
    );
    source.shutdown().await;
    owner.shutdown().await;
}

/// 单进程没有候选：离线 uid 的每次推送都确定是 NoRoute，扇出窗口不计次，也不会转成 Busy。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_single_process_push_to_an_offline_uid_is_always_no_route() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    source
        .set_local_push(|_, _, _, _| Err(Reject::NoRoute))
        .unwrap();
    let offline = Uid(Bytes::from_static(b"offline-solo"));
    for _ in 0..FANOUT_BURST * 2 {
        let pushed = source
            .push_user(offline.clone(), KIND_CONNECTION_PUSH, [0; 16], Bytes::new())
            .await;
        assert_eq!(pushed, Err(UserPushError::Rejected(Reject::NoRoute)));
        let told = source.tell(
            Dest::User(offline.clone()),
            KIND_CONNECTION_PUSH,
            Bytes::new(),
        );
        assert_eq!(told, Err(Reject::NoRoute));
    }
    let metrics = source.metrics();
    assert_eq!(
        metrics
            .user_convergence_suppressions
            .load(Ordering::Relaxed),
        0
    );
    source.shutdown().await;
}

struct NoOwnerHere;

impl MailboxHandler for NoOwnerHere {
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

/// 用完窗口内的扇出次数，每次都由全部候选确认 NoRoute。
async fn confirm_offline(source: &FabricHandle, uid: &str) {
    for _ in 0..FANOUT_BURST {
        assert_eq!(acked_push(source, uid).await, Err(AckError::NoRoute));
    }
}

/// 全部候选都确认过 NoRoute 后，窗口内被抑制的推送可以如实报 NoRoute，调用方据此放弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_suppressed_push_after_a_confirmed_no_route_fanout_is_no_route() {
    let (source, peer) = source_with_owner_peer(Arc::new(NoOwnerHere)).await;
    confirm_offline(&source, "confirmed-offline").await;
    assert_eq!(
        acked_push(&source, "confirmed-offline").await,
        Err(AckError::NoRoute)
    );
    let uid = Uid(Bytes::from_static(b"confirmed-offline"));
    let tell = source.tell(Dest::User(uid), KIND_CONNECTION_PUSH, Bytes::new());
    assert_eq!(tell, Err(Reject::NoRoute));
    let metrics = source.metrics();
    assert_eq!(
        metrics.user_convergence_fanout.load(Ordering::Relaxed),
        u64::from(FANOUT_BURST)
    );
    assert_eq!(
        metrics
            .user_convergence_suppressions
            .load(Ordering::Relaxed),
        2
    );
    source.shutdown().await;
    peer.shutdown().await;
}

/// Presence Put 说明用户上线过：之前的否定确认作废，后续抑制回到 Busy。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_presence_put_voids_the_no_route_confirmation() {
    let (source, peer) = source_with_owner_peer(Arc::new(NoOwnerHere)).await;
    confirm_offline(&source, "rebound").await;
    let uid = Uid(Bytes::from_static(b"rebound"));
    source
        .presence()
        .put(uid.clone(), peer.local_id(), peer.local_generation(), 1)
        .unwrap();
    assert!(source.presence().evict(&uid, peer.local_id(), 1));
    assert_eq!(acked_push(&source, "rebound").await, Err(AckError::Busy));
    source.shutdown().await;
    peer.shutdown().await;
}

/// 在 admission 上阻塞，直到发送端放行：owner 的 reader 停住，所有 ack 都回不来。
/// 阻塞放在 `block_in_place` 里，被停住的 worker 交出调度核，测试自身的计时器仍能推进。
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

async fn acked_push(source: &FabricHandle, uid: impl Into<String>) -> Result<(), AckError> {
    source
        .tell_acked(
            Dest::User(Uid(Bytes::from(uid.into()))),
            crate::types::KIND_CONNECTION_PUSH,
            Bytes::new(),
            Duration::from_secs(30),
        )
        .await
}

type StalledPushes = (
    FabricHandle,
    FabricHandle,
    std::sync::mpsc::Sender<()>,
    Vec<tokio::task::JoinHandle<Result<(), AckError>>>,
);

/// 起 `count` 个互不相同 uid 的 acked 收敛推送，owner 的 admission 停住，直到它们都登记了 ack 槽。
async fn stalled_acked_pushes(count: usize) -> StalledPushes {
    let (release, receiver) = std::sync::mpsc::channel();
    let (source, owner) =
        source_with_owner_peer(Arc::new(StalledAdmit(std::sync::Mutex::new(receiver)))).await;
    let mut pending = Vec::new();
    for index in 0..count {
        let source = source.clone();
        pending.push(tokio::spawn(async move {
            acked_push(&source, format!("acked-{index}")).await
        }));
    }
    tokio::time::timeout(EVENT_LIMIT, async {
        while source.metrics().ack_in_flight.load(Ordering::Acquire) < count as u64 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("acked fanouts register their ack slots");
    (source, owner, release, pending)
}

/// acked 收敛扇出每个占 N-1 个 ack 槽，同时在途数有上限，满后立即 Overloaded。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acked_convergence_fanouts_in_flight_are_bounded() {
    let (source, owner, release, pending) = stalled_acked_pushes(ACKED_IN_FLIGHT).await;
    assert_eq!(
        acked_push(&source, "one-too-many").await,
        Err(AckError::Overloaded)
    );
    assert_eq!(
        source
            .metrics()
            .user_convergence_acked_full
            .load(Ordering::Relaxed),
        1
    );
    drop(release);
    for task in pending {
        assert_eq!(task.await.unwrap(), Ok(()));
    }
    source.shutdown().await;
    owner.shutdown().await;
}

/// 在途额度满时的 Overloaded 是可重试背压，重试不能花掉该 uid 的扇出窗口，否则几次后被短路成 NoRoute。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn overloaded_acked_retries_do_not_spend_the_uid_fanout_window() {
    let (source, owner, release, pending) = stalled_acked_pushes(ACKED_IN_FLIGHT).await;
    for _ in 0..FANOUT_BURST * 2 {
        assert_eq!(
            acked_push(&source, "retried").await,
            Err(AckError::Overloaded)
        );
    }
    let fanouts = || {
        source
            .metrics()
            .user_convergence_fanout
            .load(Ordering::Relaxed)
    };
    assert_eq!(fanouts(), ACKED_IN_FLIGHT as u64);
    drop(release);
    for task in pending {
        assert_eq!(task.await.unwrap(), Ok(()));
    }
    assert_eq!(acked_push(&source, "retried").await, Ok(()));
    assert_eq!(fanouts(), ACKED_IN_FLIGHT as u64 + 1);
    source.shutdown().await;
    owner.shutdown().await;
}

/// 调用方放弃等待时，acked 在途额度与按 peer 的 ack 份额都要随 future 一起归还。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn aborting_an_acked_user_push_releases_its_fanout_and_peer_quota() {
    let (source, owner, release, mut pending) = stalled_acked_pushes(1).await;
    let peer = owner.local_id();
    assert_eq!(source.inner.acks.peer_quota_used(peer), 1);
    let task = pending.pop().expect("one acked push");
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    assert_eq!(source.metrics().ack_in_flight.load(Ordering::Acquire), 0);
    assert_eq!(source.inner.acks.peer_quota_used(peer), 0);
    let held: Vec<_> = (0..ACKED_IN_FLIGHT)
        .map(|_| {
            source
                .inner
                .user_fanout
                .try_acked()
                .expect("the aborted push returned its acked lease")
        })
        .collect();
    assert!(source.inner.user_fanout.try_acked().is_none());
    drop((held, release));
    source.shutdown().await;
    owner.shutdown().await;
}
