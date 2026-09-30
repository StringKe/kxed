use super::*;
use tokio::sync::Notify;

static ENTERED: Notify = Notify::const_new();
static GATE: Notify = Notify::const_new();

struct Blob;

impl Resident for Blob {
    type Call = Vec<u8>;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-blob";
    const KIND: u16 = 40_506;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 40_000;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Blob) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Vec<u8>,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async {
            ENTERED.notify_one();
            GATE.notified().await;
            Ok(Unit)
        })
    }
}

fn blob_call(
    service: &Arc<ResidentService>,
) -> impl std::future::Future<Output = ResidentCallReply> {
    let service = service.clone();
    let payload = vec![7u8; 39_000];
    let call = crate::wire::encode_bounded(&payload, Blob::MAX_ENCODED_CALL_BYTES).unwrap();
    async move {
        let id = ResidentId::new("room-blob").unwrap();
        let limit = Blob::MAX_ENCODED_REPLY_BYTES as u32;
        accept_call::<Blob>(&service, id, call, limit, PATIENT).await
    }
}

/// 进程级邮箱字节预算耗尽时，即使单实体邮箱还有空位，入站 call 也回 `Busy` 并计入 `reason="bytes"`；处理完成后预算归还。
#[tokio::test]
async fn an_exhausted_mailbox_byte_budget_rejects_calls_with_busy_and_recovers() {
    let local = NodeId(1);
    let settings = ResidentSettings {
        capacity_mailbox_bytes: crate::wire::MAX_PAYLOAD,
        ..release_settings(Duration::from_millis(100))
    };
    let (service, placement) =
        ResidentService::for_clustered_test(settings, AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);

    let running = tokio::spawn(blob_call(&service));
    ENTERED.notified().await;

    assert_eq!(blob_call(&service).await, ResidentCallReply::Busy);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.mailbox_reject_bytes, 1);
    assert_eq!(snapshot.mailbox_reject_full, 0);

    GATE.notify_one();
    assert!(matches!(running.await.unwrap(), ResidentCallReply::Ok(_)));

    let next = tokio::spawn(blob_call(&service));
    ENTERED.notified().await;
    GATE.notify_one();
    assert!(matches!(next.await.unwrap(), ResidentCallReply::Ok(_)));
}
