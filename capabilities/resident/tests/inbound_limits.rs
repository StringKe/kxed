use bytes::Bytes;
use kxed_core::plugin::AppState;
use kxed_resident::{
    decode_bounded, dispatch_call, dispatch_notify, encode_bounded, Resident, ResidentCallError,
    ResidentCallFrame, ResidentCallReply, ResidentCtx, ResidentDecl, ResidentFuture, ResidentId,
    ResidentService, ResidentSettings, WIRE_MAX_PAYLOAD,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct Observed {
    activated: AtomicUsize,
    calls: AtomicUsize,
}

struct Limited(Arc<Observed>);

impl Resident for Limited {
    type Call = Vec<u8>;
    type Reply = usize;
    type Error = String;
    const NAMESPACE: &'static str = "test.resident.inbound-limits";
    const KIND: u16 = 45_205;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async move {
            let observed = ctx.state::<Observed>().unwrap();
            observed.activated.fetch_add(1, Ordering::Relaxed);
            Ok(Self(observed))
        })
    }

    fn handle<'a>(
        &'a mut self,
        call: Vec<u8>,
        _: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<usize, String>> {
        Box::pin(async move {
            self.0.calls.fetch_add(1, Ordering::Relaxed);
            Ok(call.len())
        })
    }
}

inventory::submit! {
    ResidentDecl {
        kind: Limited::KIND,
        namespace: Limited::NAMESPACE,
        type_path: concat!(module_path!(), "::Limited"),
        version: Limited::VERSION,
        max_call_bytes: Limited::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Limited::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Limited::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Limited>,
    }
}

fn service() -> (Arc<ResidentService>, Arc<Observed>) {
    let state = AppState::with_framework_state(Observed::default()).unwrap();
    let observed = state.get::<Observed>().unwrap();
    (
        Arc::new(ResidentService::new(ResidentSettings::default(), state).unwrap()),
        observed,
    )
}

fn frame(id: &ResidentId, call: Vec<u8>) -> Bytes {
    let frame = ResidentCallFrame {
        kind: Limited::KIND,
        version: Limited::VERSION,
        id: id.clone(),
        call: encode_bounded(&call, WIRE_MAX_PAYLOAD).unwrap(),
        reply_limit: Limited::MAX_ENCODED_REPLY_BYTES as u32,
        hops: 0,
        budget_ms: 5_000,
    };
    encode_bounded(&frame, WIRE_MAX_PAYLOAD).unwrap()
}

#[tokio::test]
async fn inbound_call_rejects_declared_overflow_before_activation_and_accepts_the_boundary() {
    let (service, observed) = service();
    let id = ResidentId::new("call-limit").unwrap();
    let reference = service.of::<Limited>(id.clone());
    assert_eq!(
        reference.call(vec![0; 64]).await,
        Err(ResidentCallError::TooLarge)
    );

    let rejected = dispatch_call(service.clone(), frame(&id, vec![0; 64])).await;
    let rejected: ResidentCallReply = decode_bounded(&rejected).unwrap();
    let active_after_rejection = service.active();
    let activated_after_rejection = observed.activated.load(Ordering::Relaxed);
    let calls_after_rejection = observed.calls.load(Ordering::Relaxed);

    assert_eq!(
        encode_bounded(&vec![0u8; 63], WIRE_MAX_PAYLOAD)
            .unwrap()
            .len(),
        64
    );
    let accepted = dispatch_call(service.clone(), frame(&id, vec![0; 63])).await;
    let accepted: ResidentCallReply = decode_bounded(&accepted).unwrap();
    service.drain();
    assert!(service.wait_drained(Duration::from_secs(1)).await);

    assert_eq!(rejected, ResidentCallReply::TooLarge);
    assert_eq!(
        (
            active_after_rejection,
            activated_after_rejection,
            calls_after_rejection
        ),
        (0, 0, 0)
    );
    assert_eq!(
        accepted,
        ResidentCallReply::Ok(encode_bounded(&63usize, 64).unwrap())
    );
    assert_eq!(observed.calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn inbound_notify_drops_declared_overflow_before_activation_and_accepts_the_boundary() {
    let (service, observed) = service();
    let id = ResidentId::new("notify-limit").unwrap();
    let reference = service.of::<Limited>(id.clone());
    assert_eq!(
        reference.notify(vec![0; 64]).await,
        Err(ResidentCallError::TooLarge)
    );

    let rejected = dispatch_notify(service.clone(), frame(&id, vec![0; 64]));
    let active_after_rejection = service.active();
    let drops_after_rejection = service.metrics_snapshot().notify_dropped_total;
    dispatch_notify(service.clone(), frame(&id, vec![0; 63])).unwrap();
    // 同一邮箱的 call 排在 notify 之后，观察计数时已完成前面的业务调用。
    reference.call(Vec::new()).await.unwrap();
    service.drain();
    assert!(service.wait_drained(Duration::from_secs(1)).await);

    assert!(rejected.is_err());
    assert_eq!(active_after_rejection, 0);
    assert_eq!(drops_after_rejection, 1);
    assert_eq!(observed.activated.load(Ordering::Relaxed), 1);
    assert_eq!(observed.calls.load(Ordering::Relaxed), 2);
}
