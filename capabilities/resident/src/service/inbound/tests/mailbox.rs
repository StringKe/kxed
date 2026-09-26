use super::*;
use tokio::sync::Notify;

static ENTERED: Notify = Notify::const_new();
static GATE: Notify = Notify::const_new();

struct Gated;

impl Resident for Gated {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-gated";
    const KIND: u16 = 40_505;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Gated) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async {
            ENTERED.notify_one();
            GATE.notified().await;
            Ok(Unit)
        })
    }
}

fn remote_call(
    service: &Arc<ResidentService>,
) -> impl std::future::Future<Output = ResidentCallReply> {
    let service = service.clone();
    let call = crate::wire::encode_bounded(&Unit, Gated::MAX_ENCODED_CALL_BYTES).unwrap();
    async move {
        let id = ResidentId::new("room-gated").unwrap();
        accept_call::<Gated>(&service, id, call, Gated::MAX_ENCODED_REPLY_BYTES as u32).await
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
        .of::<Gated>(ResidentId::new("room-gated").unwrap())
        .notify(Unit)
        .await
        .expect("the single mailbox slot takes the notify");

    assert_eq!(remote_call(&service).await, ResidentCallReply::Busy);
    assert_eq!(service.metrics_snapshot().mailbox_reject_full, 1);

    GATE.notify_one();
    assert!(matches!(running.await.unwrap(), ResidentCallReply::Ok(_)));
    GATE.notify_one();
}
