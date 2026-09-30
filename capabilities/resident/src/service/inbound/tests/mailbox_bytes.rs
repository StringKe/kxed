use super::*;
use crate::actor::mailbox_charge;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use tokio::sync::Notify;

/// 第一次 handler 调用停在 gate 上，把后续消息压在邮箱里；`activated` 证明是否发生过冷激活。
#[derive(Default)]
pub(super) struct Probe {
    pub(super) activated: AtomicUsize,
    pub(super) handled: AtomicUsize,
    pub(super) entered: Notify,
    pub(super) gate: Notify,
}

impl Probe {
    pub(super) async fn pass(&self) {
        if self.handled.fetch_add(1, SeqCst) == 0 {
            self.entered.notify_one();
            self.gate.notified().await;
        }
    }
}

pub(super) fn owner(settings: ResidentSettings) -> (Arc<ResidentService>, Arc<Probe>) {
    let state = AppState::with_framework_state(Probe::default()).unwrap();
    let probe = state.get::<Probe>().unwrap();
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(settings, state, local);
    placement.publish_single(local, local);
    (Arc::new(service), probe)
}

/// 许可证在 actor 收尾时归还，可能晚于调用方拿到结局，所以轮询到期望值。
pub(super) async fn settle(service: &ResidentService, expected: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let in_use = service.metrics_snapshot().mailbox_bytes;
        if in_use == expected {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "邮箱字节占用停在 {in_use}，期望 {expected}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

struct Counted(Arc<Probe>);

impl Resident for Counted {
    type Call = Vec<u8>;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-counted";
    const KIND: u16 = 40_510;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 40_000;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move {
            let probe = ctx.state::<Probe>().unwrap();
            probe.activated.fetch_add(1, SeqCst);
            Ok(Self(probe))
        })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Vec<u8>,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async move {
            self.0.pass().await;
            Ok(Unit)
        })
    }
}

/// 字节预算占满时冷 key 的 call 与 notify 就地拒绝，不从存储重建实体，也不占实例名额。
#[tokio::test]
async fn a_cold_key_is_not_activated_while_the_mailbox_byte_budget_is_exhausted() {
    let (service, probe) = owner(ResidentSettings {
        capacity_mailbox_bytes: crate::wire::MAX_PAYLOAD,
        ..release_settings(Duration::from_millis(100))
    });
    let blob = vec![7u8; 39_000];
    let call = crate::wire::encode_bounded(&blob, Counted::MAX_ENCODED_CALL_BYTES).unwrap();
    let limit = Counted::MAX_ENCODED_REPLY_BYTES as u32;
    let running = tokio::spawn({
        let (service, call) = (service.clone(), call.clone());
        let hot = ResidentId::new("room-hot").unwrap();
        async move { accept_call::<Counted>(&service, hot, call, limit, PATIENT).await }
    });
    probe.entered.notified().await;

    let cold = ResidentId::new("room-cold").unwrap();
    let remote = accept_call::<Counted>(&service, cold.clone(), call.clone(), limit, PATIENT);
    assert_eq!(remote.await, ResidentCallReply::Busy);
    assert!(matches!(
        accept_notify::<Counted>(&service, cold.clone(), call),
        NotifyOutcome::Dropped(NotifyDropReason::Mailbox)
    ));
    let local = service.of::<Counted>(cold);
    let local = local.call_until(blob, Duration::from_millis(200)).await;
    assert_eq!(local, Err(ResidentCallError::Busy));

    assert_eq!(probe.activated.load(SeqCst), 1, "预算耗尽时冷 key 仍被激活");
    assert_eq!(service.active(), 1);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_reject_capacity, 0);
    assert_eq!(snapshot.notify_dropped_capacity, 0);
    assert!(snapshot.mailbox_reject_bytes >= 3);

    probe.gate.notify_one();
    assert!(matches!(running.await.unwrap(), ResidentCallReply::Ok(_)));
    settle(&service, 0).await;
}

struct Tiny(Arc<Probe>);

impl Resident for Tiny {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-tiny";
    const KIND: u16 = 40_511;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move { Ok(Self(ctx.state::<Probe>().unwrap())) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async move {
            self.0.pass().await;
            Ok(Unit)
        })
    }
}

/// 编码为 0 字节的消息仍按固定开销计费，否则它们可以无视预算把邮箱塞满。
#[tokio::test]
async fn zero_byte_messages_are_charged_a_fixed_overhead() {
    let charge = mailbox_charge::<Tiny>(0);
    assert!(charge > 0);
    let (service, probe) = owner(ResidentSettings {
        capacity_mailbox_bytes: 2 * charge,
        ..release_settings(Duration::from_millis(100))
    });
    let call = crate::wire::encode_bounded(&Unit, Tiny::MAX_ENCODED_CALL_BYTES).unwrap();
    assert!(call.is_empty());
    let room = ResidentId::new("room-tiny").unwrap();
    let notify = || accept_notify::<Tiny>(&service, room.clone(), call.clone());

    assert!(matches!(notify(), NotifyOutcome::Queued));
    probe.entered.notified().await;
    assert!(matches!(notify(), NotifyOutcome::Queued));
    assert_eq!(service.metrics_snapshot().mailbox_bytes, 2 * charge);
    assert!(matches!(
        notify(),
        NotifyOutcome::Dropped(NotifyDropReason::Mailbox)
    ));
    assert_eq!(service.metrics_snapshot().mailbox_reject_bytes, 1);

    probe.gate.notify_one();
    settle(&service, 0).await;
}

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
