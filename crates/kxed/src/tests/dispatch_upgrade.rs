//! 滚动升级期抬升 `#[dispatch]` version 后，打到旧版本进程的调用在 handler 之前被拒绝、确定未执行，调用方回落本机完成它。

use super::dispatch::{dispatch_runtime, wait_for_dispatch_mesh, StructuredDispatchError};
use super::*;
use crate::__private::DispatchReply;
use kxed_fabric::AskHandlerError;
use std::sync::atomic::AtomicUsize;

#[dispatch]
async fn upgraded_dispatch(
    _ctx: &AppCtx,
    value: u32,
) -> std::result::Result<u32, StructuredDispatchError> {
    Ok(value + 1)
}

/// 旧版本进程对新 version 的帧只会回版本不符。
struct OldVersion {
    asks: Arc<AtomicUsize>,
}

impl MailboxHandler for OldVersion {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> crate::__private::DispatchFut {
        self.asks.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Err(AskHandlerError::from(Bytes::from_static(
                b"dispatch schema mismatch",
            )))
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_refused_by_an_older_version_runs_on_the_caller() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let asks = Arc::new(AtomicUsize::new(0));
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("old node config");
    config.node_id = kxed_fabric::NodeId(1_100);
    config.generation = 1_100;
    let old = FabricHandle::boot(config, Arc::new(OldVersion { asks: asks.clone() }))
        .await
        .expect("old node boot");
    let seed = old.gossip_advertise().expect("old node gossip").to_string();
    let caller = dispatch_runtime(1_200, Some(seed)).await;
    wait_for_dispatch_mesh(&caller.fabric, &old).await;
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while caller.fabric.eligible_task_load_snapshot().len() != 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the old node did not become a dispatch candidate");
    let ctx = super::dispatch::caller_ctx(&caller);

    let identity = concat!(env!("CARGO_CRATE_NAME"), "::upgraded_dispatch");
    let registration = crate::mailbox::dispatch_registration(kxed_core::key_of(identity))
        .expect("upgraded_dispatch is registered");
    let busy = crate::mailbox::dispatch_route(&ctx).expect("local route");
    assert!(busy.is_local());
    let route = crate::mailbox::dispatch_route(&ctx).expect("old node route");
    assert_eq!(route.target, old.local_id());
    let frame = crate::__private::dispatch_request(
        registration.key,
        identity,
        registration.version,
        &41_u32,
    )
    .expect("frame");
    let deadline = route.deadline();
    let reply = crate::__private::dispatch_remote_until(route, frame, deadline)
        .await
        .unwrap_or_else(|error| panic!("a refused call must be rerouted: {error:?}"));
    drop(busy);
    drop(ctx);
    let decoded = crate::postcard_from::<DispatchReply<u32, StructuredDispatchError>>(&reply)
        .expect("reply decodes");

    caller.shutdown().await.expect("caller shutdown");
    old.shutdown().await;

    assert!(
        matches!(decoded, DispatchReply::Ok(42)),
        "the call must run on the caller"
    );
    assert_eq!(asks.load(Ordering::SeqCst), 1);
}
