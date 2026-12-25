use super::*;
use tokio::sync::Notify;

static ENTERED: Notify = Notify::const_new();
static GATE: Notify = Notify::const_new();

struct Gated;

impl Resident for Gated {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.inbound-gated";
    const KEY: u64 = 40_505;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Gated)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        ENTERED.notify_one();
        GATE.notified().await;
        Ok(Unit)
    }
}

fn remote_call(
    service: &Arc<ResidentService>,
) -> impl std::future::Future<Output = ResidentCallReply> + use<> {
    let service = service.clone();
    let call = crate::resident::wire::encode_bounded(&Unit, Gated::MAX_ENCODED_CALL_BYTES).unwrap();
    async move {
        let id = ResidentId::new("room-gated").unwrap();
        let limit = Gated::MAX_ENCODED_REPLY_BYTES as u32;
        accept_call::<Gated>(&service, id, call, limit, PATIENT).await
    }
}

/// 远端 call 撞上满邮箱与本地路径一样计入 `kxed_resident_mailbox_reject_total{reason="full"}`，并回 `Busy`。
#[tokio::test]
async fn a_remote_call_into_a_full_mailbox_is_busy_and_counted() {
    let local = NodeId(1);
    let settings = ResidentSettings {
        capacity_mailbox: 1,
        ..release_settings(Duration::from_millis(100))
    };
    let (service, placement) =
        ResidentService::for_clustered_test(settings, AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);

    let running = tokio::spawn(remote_call(&service));
    ENTERED.notified().await;
    service
        .resident::<Gated>(ResidentId::new("room-gated").unwrap())
        .notify(Unit)
        .await
        .expect("the single mailbox slot takes the notify");

    assert_eq!(remote_call(&service).await, ResidentCallReply::Busy);
    assert_eq!(service.metrics_snapshot().mailbox_reject_full, 1);

    GATE.notify_one();
    assert!(matches!(running.await.unwrap(), ResidentCallReply::Ok(_)));
    GATE.notify_one();
}

/// 每次 900ms，不触发 handler 超时，四次排队合计超过 owner 侧上限。
struct Paced;

impl Resident for Paced {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.inbound-paced";
    const KEY: u64 = 40_507;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Paced)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        tokio::time::sleep(Duration::from_millis(900)).await;
        Ok(Unit)
    }
}

/// 调用方预算再长，积压在邮箱里的入站 call 最多等 `activate_timeout + call_timeout` 就回 `Timeout`，不随队长占着 owner 的 ask。
#[tokio::test(start_paused = true)]
async fn a_backlogged_remote_call_times_out_on_the_owner() {
    let local = NodeId(1);
    let settings = ResidentSettings {
        call_timeout: Duration::from_secs(1),
        activate_timeout: Duration::from_secs(1),
        deactivate_timeout: Duration::from_millis(100),
        placement_release_timeout: Duration::from_millis(100),
        ..ResidentSettings::default()
    };
    let (service, placement) =
        ResidentService::for_clustered_test(settings, AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let call = crate::resident::wire::encode_bounded(&Unit, Paced::MAX_ENCODED_CALL_BYTES).unwrap();
    let started = tokio::time::Instant::now();
    let calls: Vec<_> = (0..4)
        .map(|_| {
            let service = service.clone();
            let call = call.clone();
            tokio::spawn(async move {
                let id = ResidentId::new("room-backlog").unwrap();
                let limit = Paced::MAX_ENCODED_REPLY_BYTES as u32;
                let reply = accept_call::<Paced>(&service, id, call, limit, PATIENT).await;
                (reply, started.elapsed())
            })
        })
        .collect();
    let mut timed_out = 0;
    for call in calls {
        let (reply, elapsed) = call.await.unwrap();
        if reply == ResidentCallReply::Timeout {
            timed_out += 1;
        } else {
            assert!(matches!(reply, ResidentCallReply::Ok(_)), "{reply:?}");
        }
        assert!(elapsed <= Duration::from_millis(2_050), "{elapsed:?}");
    }
    assert_eq!(timed_out, 2, "两次 900ms 之后的积压在 2s 上限处回 Timeout");
}
