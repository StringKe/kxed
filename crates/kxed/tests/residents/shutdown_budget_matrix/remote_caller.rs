//! 远端 `#[dispatch]` 的调用方：只接入 Fabric，不 hosting Resident、不执行 Task。它的 ask 期限远长于
//! 停机窗口，停机期间不会发出 CancelAsk，对接收侧与 cancel 帧丢失、调用方静默是同一局面。

use super::{enter, Phase};
use bytes::Bytes;
use kxed::{AppErr, Running};
use kxed_fabric::{
    AskErr, AskHandlerError, Dest, Envelope, FabricConfig, FabricHandle, MailboxHandler, NodeId,
};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

const DISPATCH_IDENTITY: &str = concat!(env!("CARGO_CRATE_NAME"), "::", "stalled_dispatch");
const SILENT_ASK_DEADLINE: Duration = Duration::from_secs(60);

#[kxed::dispatch]
async fn stalled_dispatch(_ctx: &kxed::AppCtx) -> Result<(), AppErr> {
    enter(Phase::Dispatch);
    std::future::pending().await
}

struct Silent;

impl MailboxHandler for Silent {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::from(Bytes::from_static(b"unused"))) })
    }
}

pub(super) struct RemoteCaller {
    fabric: FabricHandle,
    ask: JoinHandle<Result<Bytes, AskErr>>,
}

impl RemoteCaller {
    pub(super) async fn expect_cut_at_receiver_limit(self, case: &str) {
        let reply = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, self.ask)
            .await
            .expect("the executing process answers the held ask")
            .expect("ask task joins");
        self.fabric.shutdown().await;
        assert!(
            matches!(&reply, Err(AskErr::Handler(body)) if body.as_ref() == b"dispatch timed out"),
            "{case}: the receiver did not cut the stalled dispatch at its own limit: {reply:?}"
        );
    }
}

async fn boot(seed: SocketAddr) -> FabricHandle {
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricConfig {
        node_id: NodeId(0xD16),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: Default::default(),
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        placement_quorum: 2,
        retire_deadline: Duration::from_secs(3),
        seeds: vec![seed.to_string()],
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    };
    FabricHandle::boot(config, Arc::new(Silent))
        .await
        .expect("caller Fabric boot")
}

/// session 建立之前的 ask 得到未送达或背压结局，重发安全；handler 开始执行后留住那一次 ask。
pub(super) async fn hang(running: &Running, started: impl Fn() -> bool) -> RemoteCaller {
    let app = running.state::<FabricHandle>().expect("FabricHandle state");
    let target = app.local_id();
    let fabric = boot(app.gossip_advertise().expect("app gossip bound")).await;
    let payload = kxed::__private::dispatch_request_bytes(
        kxed::__private::key_of(DISPATCH_IDENTITY),
        DISPATCH_IDENTITY,
        1,
        kxed::__private::postcard_bytes(&()).expect("argument encoding"),
    )
    .expect("dispatch envelope");
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let caller = fabric.clone();
        let frame = payload.clone();
        let ask = tokio::spawn(async move {
            caller
                .ask(
                    Dest::Node(target),
                    kxed::__private::DISPATCH_KIND,
                    frame,
                    SILENT_ASK_DEADLINE,
                )
                .await
        });
        while !ask.is_finished() {
            if started() {
                return RemoteCaller { fabric, ask };
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the remote dispatch handler never started"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let result = ask.await.expect("ask task joins");
        assert!(
            matches!(
                result,
                Err(AskErr::PeerDead | AskErr::NoRoute | AskErr::Busy | AskErr::Overloaded)
            ),
            "unexpected outcome before the handler started: {result:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
