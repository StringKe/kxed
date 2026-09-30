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
            NodeCapabilities::ALL,
        )],
    );
    source
        .set_local_push(|_, _, _, _| Err(Reject::NoRoute))
        .unwrap();
    (source, owner)
}

/// 离线用户的推送是稳态：同一 uid 在窗口内的收敛扇出次数有上限，超出后短路成 NoRoute。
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
        assert_eq!(push(&offline), Err(Reject::NoRoute));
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
        metrics.user_convergence_suppressed.load(Ordering::Relaxed),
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

/// acked 收敛扇出每个占 N-1 个 ack 槽，同时在途数有上限，满后立即 Overloaded。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acked_convergence_fanouts_in_flight_are_bounded() {
    let (release, receiver) = std::sync::mpsc::channel();
    let (source, owner) =
        source_with_owner_peer(Arc::new(StalledAdmit(std::sync::Mutex::new(receiver)))).await;
    let mut pending = Vec::new();
    for index in 0..ACKED_IN_FLIGHT {
        let source = source.clone();
        pending.push(tokio::spawn(async move {
            source
                .tell_acked(
                    Dest::User(Uid(Bytes::from(format!("acked-{index}")))),
                    crate::types::KIND_CONNECTION_PUSH,
                    Bytes::new(),
                    Duration::from_secs(30),
                )
                .await
        }));
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while source.metrics().ack_inflight.load(Ordering::Acquire) < ACKED_IN_FLIGHT as u64 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("acked fanouts register their ack slots");

    assert_eq!(
        source
            .tell_acked(
                Dest::User(Uid(Bytes::from_static(b"one-too-many"))),
                crate::types::KIND_CONNECTION_PUSH,
                Bytes::new(),
                Duration::from_secs(30),
            )
            .await,
        Err(AckErr::Overloaded)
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
