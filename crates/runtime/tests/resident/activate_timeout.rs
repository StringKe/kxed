//! `activate` 超过 `residents.activate_timeout`：本地排队的调用与远端调用方都收到终局 `Timeout`，卡住的 activate future 被丢弃，不留半初始化实例；下一次调用重新冷激活，fence 严格大于超时的那一次。存储挂起时调用因此有界。

mod support;

use kxed_core::plugin::AppState;
use kxed_core::testing::geometric_midpoint;
use kxed_runtime::resident::{
    decode_bounded, dispatch_call, encode_bounded, Resident, ResidentCallError, ResidentCallFrame,
    ResidentCallReply, ResidentCtx, ResidentId, ResidentRegistration, ResidentService,
    ResidentSettings, WIRE_MAX_PAYLOAD,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::wait_until;

const ACTIVATE_TIMEOUT: Duration = Duration::from_millis(100);

/// 每个 id 的激活脚本：同一测试二进制里的用例并行运行，按 id 隔离。
#[derive(Default)]
struct Script {
    stalling: bool,
    stalled_fences: Vec<u64>,
    dropped: usize,
}

static SCRIPTS: Mutex<BTreeMap<String, Script>> = Mutex::new(BTreeMap::new());

fn script<T>(id: &str, edit: impl FnOnce(&mut Script) -> T) -> T {
    edit(SCRIPTS.lock().unwrap().entry(id.to_owned()).or_default())
}

/// 卡住的 activate 持有它；future 被框架丢弃时计数。
struct Stalled(String);

impl Drop for Stalled {
    fn drop(&mut self) {
        script(&self.0, |script| script.dropped += 1);
    }
}

/// 回复本次激活的 fence。
struct Stalling {
    fence: u64,
}

impl Resident for Stalling {
    type Call = u8;
    type Reply = u64;
    type Error = String;
    const NAME: &'static str = "test.resident.activate-timeout";
    const KEY: u64 = 45_301;
    const MAX_ENCODED_CALL_BYTES: usize = 16;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(ctx: &ResidentCtx) -> Result<Self, String> {
        let id = ctx.id().as_str().to_owned();
        if script(&id, |script| {
            script.stalled_fences.push(ctx.fence());
            script.stalling
        }) {
            let _stalled = Stalled(id);
            std::future::pending::<()>().await;
        }
        Ok(Self { fence: ctx.fence() })
    }

    async fn handle(&mut self, _: u8, _: &ResidentCtx) -> Result<u64, String> {
        Ok(self.fence)
    }
}

inventory::submit! {
    ResidentRegistration {
        key: Stalling::KEY,
        name: Stalling::NAME,
        type_path: concat!(module_path!(), "::Stalling"),
        max_call_bytes: Stalling::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Stalling::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Stalling::IDLE_TIMEOUT,
        erased: kxed_runtime::resident::erased_resident::<Stalling>,
    }
}

fn service() -> (Arc<ResidentService>, ResidentSettings) {
    let settings = ResidentSettings {
        activate_timeout: ACTIVATE_TIMEOUT,
        ..ResidentSettings::default()
    };
    let service = ResidentService::new(settings.clone(), AppState::default()).unwrap();
    (Arc::new(service), settings)
}

fn stall(id: &str) -> ResidentId {
    script(id, |script| script.stalling = true);
    ResidentId::new(id).unwrap()
}

#[tokio::test]
async fn queued_calls_time_out_with_the_activation_and_the_next_call_reactivates() {
    let (service, settings) = service();
    let id = stall("stalled-local");
    let reference = service.resident::<Stalling>(id.clone());
    // 上界取激活期限与调用期限的几何中点：两个调用都在激活超时时结束，而不是各自等满 `call_timeout`。
    let bound = geometric_midpoint(ACTIVATE_TIMEOUT, settings.call_timeout);
    let (first, queued) = tokio::time::timeout(bound, async {
        tokio::join!(reference.call(0), reference.call(0))
    })
    .await
    .expect("calls queued on a stalled activate outlived activate_timeout");
    assert_eq!(first, Err(ResidentCallError::Timeout));
    assert_eq!(queued, Err(ResidentCallError::Timeout));
    wait_until(
        || script("stalled-local", |script| script.dropped) == 1,
        "the stalled activate future was dropped",
    )
    .await;
    wait_until(
        || service.metrics_snapshot().instances == 0,
        "the timed-out activation left no instance behind",
    )
    .await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_timeout, 1);
    assert_eq!(snapshot.activate_ok, 0);
    assert_eq!(snapshot.activate_in_flight, 0);
    assert_eq!(snapshot.call_retry_total, 0, "Timeout is terminal");
    assert_eq!(
        snapshot.handle_call_ok, 0,
        "no handler ran on the stalled activation"
    );

    script("stalled-local", |script| script.stalling = false);
    let fence = reference.call(0).await.unwrap();
    let stalled = script("stalled-local", |script| script.stalled_fences.clone());
    assert_eq!(stalled.len(), 2, "the next call must activate again");
    assert!(
        fence > stalled[0],
        "the reactivation fence {fence} is not above the timed-out one {}",
        stalled[0]
    );
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_ok, 1);
    assert_eq!(snapshot.activate_timeout, 1);
    assert_eq!(snapshot.instances, 1);

    service.drain();
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
}

#[tokio::test]
async fn a_remote_caller_gets_timeout_when_the_owner_activate_stalls() {
    let (service, _) = service();
    let id = stall("stalled-remote");
    let frame = ResidentCallFrame {
        kind: Stalling::KEY,
        id,
        call: encode_bounded(&0_u8, WIRE_MAX_PAYLOAD).unwrap(),
        reply_limit: Stalling::MAX_ENCODED_REPLY_BYTES as u32,
        hops: 0,
        budget_ms: 5_000,
    };
    let reply = dispatch_call(
        service.clone(),
        encode_bounded(&frame, WIRE_MAX_PAYLOAD).unwrap(),
    )
    .await;
    assert_eq!(
        decode_bounded::<ResidentCallReply>(&reply).unwrap(),
        ResidentCallReply::Timeout
    );
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_timeout, 1);
    assert_eq!(snapshot.activate_in_flight, 0);

    service.drain();
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
}
