//! 远端 `#[dispatch]` 的调用方：只接入 Fabric，不 hosting Resident、不执行 Task。它的 ask 期限远长于停机窗口，停机期间不会发出 CancelAsk，对接收侧与 cancel 帧丢失、调用方静默是同一局面。

use super::{enter, Phase};
use bytes::Bytes;
use kxed::app::{AppCtxAccess as _, Running};
use kxed::AppErr;
use kxed_runtime::fabric::{
    AskError, AskHandlerError, Dest, Envelope, FabricHandle, FabricSettings, MailboxHandler, NodeId,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

const DISPATCH_NAME: &str = "stalled_dispatch";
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
    ask: JoinHandle<Result<Bytes, AskError>>,
}

impl RemoteCaller {
    pub(super) async fn expect_cut_at_receiver_limit(self, case: &str) {
        let reply = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, self.ask)
            .await
            .expect("the executing process answers the held ask")
            .expect("ask task joins");
        self.fabric.shutdown().await;
        assert!(
            matches!(&reply, Err(AskError::Handler(body)) if body.as_ref() == b"dispatch timed out"),
            "{case}: the receiver did not cut the stalled dispatch at its own limit: {reply:?}"
        );
    }
}

pub(super) async fn boot() -> FabricHandle {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let seed = socket.local_addr().unwrap();
    let repository = crate::support::clustered(vec![seed.to_string()])
        .with_override("fabric.gossip.bind", seed.to_string())
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 2)
        .unwrap()
        .load()
        .unwrap();
    let mut config = FabricSettings::from_repository(&repository).unwrap();
    config.node_id = NodeId(0xD16);
    config.generation = 1;
    config.explicit_identity = true;
    config.capabilities = Default::default();
    drop(socket);
    FabricHandle::boot(config, Arc::new(Silent))
        .await
        .expect("caller Fabric boot")
}

pub(super) async fn converge(running: &Running, remote: &FabricHandle) {
    let app = running.state::<FabricHandle>().expect("FabricHandle state");
    let resident = running
        .state::<kxed::resident::ResidentService>()
        .expect("resident service");
    let converged = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let placement = resident.placement_metrics_snapshot();
            if app.placement_agreement().holds()
                && remote.placement_agreement().holds()
                && placement.primed
                && !placement.degraded
                && placement.takeover_settled
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        converged.is_ok(),
        "two-node placement did not converge: app={:?}, caller={:?}, resident={:?}",
        app.resident_hosts(),
        remote.resident_hosts(),
        resident.placement_metrics_snapshot(),
    );
}

/// session 建立之前的 ask 得到未送达或背压结局，重发安全；handler 开始执行后留住那一次 ask。
pub(super) async fn hang(
    running: &Running,
    fabric: FabricHandle,
    started: impl Fn() -> bool,
) -> RemoteCaller {
    let app = running.state::<FabricHandle>().expect("FabricHandle state");
    let target = app.local_id();
    let payload = kxed::__private::dispatch_request(
        kxed::__private::key_of(DISPATCH_NAME),
        DISPATCH_NAME,
        1,
        &(),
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
                Err(AskError::PeerDead | AskError::NoRoute | AskError::Busy | AskError::Overloaded)
            ),
            "unexpected outcome before the handler started: {result:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
