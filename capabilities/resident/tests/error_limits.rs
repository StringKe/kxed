use kxed_core::plugin::AppState;
use kxed_resident::{
    decode_bounded, dispatch_call, encode_bounded, Resident, ResidentCallError, ResidentCallFrame,
    ResidentCallReply, ResidentCtx, ResidentId, ResidentRegistration, ResidentService,
    ResidentSettings, WIRE_MAX_PAYLOAD,
};
use std::sync::Arc;
use std::time::Duration;

const OVERSIZED_ACTIVATE: &str = "oversized-activate";

/// Call 是业务错误的字节数，0 表示成功。
struct Verbose;

impl Resident for Verbose {
    type Call = u16;
    type Reply = ();
    type Error = String;
    const NAME: &'static str = "test.resident.error-limits";
    const KEY: u64 = 45_206;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(ctx: &ResidentCtx) -> Result<Self, String> {
        if ctx.id().as_str() == OVERSIZED_ACTIVATE {
            Err("a".repeat(200))
        } else {
            Ok(Self)
        }
    }

    async fn handle(&mut self, call: u16, _: &ResidentCtx) -> Result<(), String> {
        match call {
            0 => Ok(()),
            length => Err("e".repeat(usize::from(length))),
        }
    }
}

inventory::submit! {
    ResidentRegistration {
        key: Verbose::KEY,
        name: Verbose::NAME,
        type_path: concat!(module_path!(), "::Verbose"),
        max_call_bytes: Verbose::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Verbose::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Verbose::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Verbose>,
    }
}

fn service() -> Arc<ResidentService> {
    Arc::new(ResidentService::new(ResidentSettings::default(), AppState::default()).unwrap())
}

async fn remote_call(
    service: &Arc<ResidentService>,
    id: &ResidentId,
    call: u16,
) -> ResidentCallReply {
    let frame = ResidentCallFrame {
        kind: Verbose::KEY,
        id: id.clone(),
        call: encode_bounded(&call, WIRE_MAX_PAYLOAD).unwrap(),
        reply_limit: Verbose::MAX_ENCODED_REPLY_BYTES as u32,
        hops: 0,
        budget_ms: 5_000,
    };
    let reply = dispatch_call(
        service.clone(),
        encode_bounded(&frame, WIRE_MAX_PAYLOAD).unwrap(),
    )
    .await;
    decode_bounded(&reply).unwrap()
}

/// 同一个业务错误不论 owner 在本机还是别的进程，调用方都要拿到同一结局；handler
/// 已执行，所以超限业务错误是 `ReplyUndeliverable`，不能与未执行的 `TooLarge` 同名。
#[tokio::test]
async fn oversized_business_errors_are_undeliverable_for_local_and_remote_callers() {
    let service = service();
    let id = ResidentId::new("handler-errors").unwrap();
    let reference = service.resident::<Verbose>(id.clone());

    assert_eq!(
        reference.call(8).await,
        Err(ResidentCallError::Business("e".repeat(8)))
    );
    // 业务错误按 CBOR 编码：文本串头 0x68（主类型 3、长度 8）加 8 个字节。
    let mut business = vec![0x68];
    business.extend_from_slice(b"eeeeeeee");
    assert_eq!(
        remote_call(&service, &id, 8).await,
        ResidentCallReply::Business(business.into())
    );

    assert_eq!(
        reference.call(200).await,
        Err(ResidentCallError::ReplyUndeliverable)
    );
    assert_eq!(
        remote_call(&service, &id, 200).await,
        ResidentCallReply::ReplyUndeliverable
    );
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.handle_call_business, 2);
    assert_eq!(snapshot.handle_call_too_large, 2);
    assert_eq!(snapshot.call_reply_undeliverable, 1);
    assert_eq!(snapshot.call_too_large, 0);

    service.drain();
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
}

/// activate 失败时 handler 从未执行，超限错误仍是 `TooLarge`。
#[tokio::test]
async fn oversized_activate_errors_are_too_large_for_local_and_remote_callers() {
    let service = service();
    let id = ResidentId::new(OVERSIZED_ACTIVATE).unwrap();

    assert_eq!(
        service.resident::<Verbose>(id.clone()).call(0).await,
        Err(ResidentCallError::TooLarge)
    );
    assert_eq!(
        remote_call(&service, &id, 0).await,
        ResidentCallReply::TooLarge
    );

    service.drain();
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
}
