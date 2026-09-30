//! 邮箱字节许可证在每条失败路径上都要归还，否则预算会随失败调用单调泄漏，直到进程对所有投递回 `Busy`。

use super::mailbox_bytes::{owner, settle, Probe};
use super::*;
use crate::actor::mailbox_charge;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Step {
    Wait,
    Panic,
    Hang,
}

struct Stepped(Arc<Probe>);

impl Resident for Stepped {
    type Call = Step;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-stepped";
    const KIND: u16 = 40_512;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move { Ok(Self(ctx.state::<Probe>().unwrap())) })
    }

    fn handle<'a>(
        &'a mut self,
        call: Step,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async move {
            match call {
                Step::Wait => self.0.pass().await,
                Step::Panic => panic!("handler panics on purpose"),
                Step::Hang => std::future::pending::<()>().await,
            }
            Ok(Unit)
        })
    }
}

/// `activate` 停在 gate 上让调用排进邮箱，放行后以业务错误失败。
struct Refuses;

impl Resident for Refuses {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-refuses";
    const KIND: u16 = 40_513;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move {
            let probe = ctx.state::<Probe>().unwrap();
            probe.entered.notify_one();
            probe.gate.notified().await;
            Err(Unit)
        })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

fn room() -> ResidentId {
    ResidentId::new("room-budget").unwrap()
}

fn remote<R: Resident>(
    service: &Arc<ResidentService>,
    call: &R::Call,
    budget: Duration,
) -> impl std::future::Future<Output = ResidentCallReply> {
    let service = service.clone();
    let call = crate::wire::encode_bounded(call, R::MAX_ENCODED_CALL_BYTES).unwrap();
    let limit = R::MAX_ENCODED_REPLY_BYTES as u32;
    async move { accept_call::<R>(&service, room(), call, limit, budget).await }
}

#[tokio::test]
async fn an_abandoned_call_returns_its_bytes_when_the_actor_skips_it() {
    let (service, probe) = owner(release_settings(Duration::from_millis(100)));
    let charge = mailbox_charge::<Stepped>(1);
    let first = tokio::spawn(remote::<Stepped>(&service, &Step::Wait, PATIENT));
    probe.entered.notified().await;

    let abandoned = remote::<Stepped>(&service, &Step::Wait, Duration::from_millis(50)).await;
    assert_eq!(abandoned, ResidentCallReply::Timeout);
    assert_eq!(service.metrics_snapshot().mailbox_bytes, 2 * charge);

    probe.gate.notify_one();
    assert!(matches!(first.await.unwrap(), ResidentCallReply::Ok(_)));
    settle(&service, 0).await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.call_abandoned_total, 1);
    assert_eq!(snapshot.handle_call_ok, 1);
}

#[tokio::test]
async fn a_panicking_handler_returns_its_bytes() {
    let (service, _probe) = owner(release_settings(Duration::from_millis(100)));
    let reply = remote::<Stepped>(&service, &Step::Panic, PATIENT).await;
    assert!(!matches!(reply, ResidentCallReply::Ok(_)));
    settle(&service, 0).await;
    assert_eq!(service.metrics_snapshot().handle_call_panic, 1);
}

#[tokio::test]
async fn a_timed_out_handler_returns_its_bytes() {
    let (service, _probe) = owner(ResidentSettings {
        call_timeout: Duration::from_millis(100),
        ..release_settings(Duration::from_millis(50))
    });
    let reply = remote::<Stepped>(&service, &Step::Hang, PATIENT).await;
    assert_eq!(reply, ResidentCallReply::Timeout);
    settle(&service, 0).await;
    assert_eq!(service.metrics_snapshot().handle_call_timeout, 1);
}

#[tokio::test]
async fn a_failed_activation_returns_the_bytes_of_every_queued_call() {
    let (service, probe) = owner(release_settings(Duration::from_millis(100)));
    let charge = mailbox_charge::<Refuses>(0);
    let calls: Vec<_> = (0..2)
        .map(|_| tokio::spawn(remote::<Refuses>(&service, &Unit, PATIENT)))
        .collect();
    probe.entered.notified().await;
    settle(&service, 2 * charge).await;

    probe.gate.notify_one();
    for call in calls {
        assert!(!matches!(call.await.unwrap(), ResidentCallReply::Ok(_)));
    }
    settle(&service, 0).await;
    assert_eq!(service.metrics_snapshot().activate_business, 1);
}

/// `stop` 排在阻塞的调用之后，随后到达的 notify 在停用后被清出邮箱，它的字节同样归还。
#[tokio::test]
async fn messages_cleared_after_deactivation_return_their_bytes() {
    let (service, probe) = owner(release_settings(Duration::from_millis(100)));
    let charge = mailbox_charge::<Stepped>(1);
    let first = tokio::spawn(remote::<Stepped>(&service, &Step::Wait, PATIENT));
    probe.entered.notified().await;

    let stopper = service.of::<Stepped>(room());
    let mut stop = std::pin::pin!(stopper.stop());
    assert!(futures_util::poll!(stop.as_mut()).is_pending());
    let late = crate::wire::encode_bounded(&Step::Wait, Stepped::MAX_ENCODED_CALL_BYTES).unwrap();
    assert!(matches!(
        accept_notify::<Stepped>(&service, room(), late),
        NotifyOutcome::Queued
    ));
    assert_eq!(service.metrics_snapshot().mailbox_bytes, 2 * charge);

    probe.gate.notify_one();
    assert!(matches!(first.await.unwrap(), ResidentCallReply::Ok(_)));
    assert_eq!(stop.await, Ok(true));
    settle(&service, 0).await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.mailbox_dropped, 1);
    assert_eq!(snapshot.handle_notify_ok, 0);
}
