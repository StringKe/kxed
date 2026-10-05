//! Mailbox drain 之后、Resident drain 之前的窗口：已激活实体继续回答远端调用与接管方的
//! release 询问，Mailbox drain 也不等在途的 Resident 调用（RESIDENT.md 第 3 节 drain 合同）。

use bytes::Bytes;
use kxed::plugin::{Plugin, PluginDrain, PluginFuture, PluginStart};
use kxed::{App, ConfigLoader, Resident, ResidentCtx, ResidentId, RuntimeConfig};
use kxed_fabric::{
    AskErr, AskHandlerError, Dest, Envelope, FabricConfig, FabricHandle, MailboxHandler, NodeId,
    KIND_RESIDENT_CALL, KIND_RESIDENT_RELEASE,
};
use kxed_resident::{
    decode_bounded, encode_bounded, ResidentCallFrame, ResidentCallReply, ResidentReleaseFrame,
    ResidentReleaseOutcome, ResidentReleaseReply, WIRE_MAX_PAYLOAD,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Clone, Default)]
struct Window {
    hold_started: Arc<Notify>,
    hold_release: Arc<Notify>,
    drain_entered: Arc<Notify>,
    drain_release: Arc<Notify>,
}

struct WindowPlugin(Window);

impl Plugin for WindowPlugin {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(self.0.clone())?;
            Ok(())
        })
    }

    // custom plugin 排在 Mailbox 之后、Resident 之前 drain，停在这里就停在两者之间。
    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.drain_entered.notify_one();
            self.0.drain_release.notified().await;
            Ok(())
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum Step {
    Echo(u32),
    Hold,
}

struct Gate(Arc<Window>);

#[kxed::resident(
    namespace = "kxed.tests.drain-window",
    messages = [Step => u32],
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
    version = 1,
)]
impl Resident for Gate {
    async fn activate(ctx: ResidentCtx) -> Result<Self, String> {
        ctx.app()
            .state::<Window>()
            .map(Self)
            .ok_or_else(|| "Window state was not provided".to_owned())
    }
}

impl kxed::Handles<Step> for Gate {
    type Reply = u32;

    async fn handle(&mut self, step: Step, _: &ResidentCtx) -> Result<u32, String> {
        match step {
            Step::Echo(value) => Ok(value + 1),
            Step::Hold => {
                self.0.hold_started.notify_one();
                self.0.hold_release.notified().await;
                Ok(0)
            }
        }
    }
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

async fn start_caller() -> (FabricHandle, String) {
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricConfig {
        node_id: NodeId(0xD17),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: Default::default(),
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        placement_quorum: 1,
        retire_deadline: Duration::from_secs(3),
        seeds: Vec::new(),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    };
    let fabric = FabricHandle::boot(config, Arc::new(Silent))
        .await
        .expect("caller Fabric boot");
    let seed = fabric
        .gossip_advertise()
        .expect("caller gossip bound")
        .to_string();
    (fabric, seed)
}

fn app_config(seed: String) -> RuntimeConfig {
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("tasks.storage.allow_process_local_in_cluster", true)
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.public.enabled", false)
        .unwrap()
        .with_override("fabric.seeds", vec![seed])
        .unwrap()
        .with_override("fabric.placement.quorum", 2)
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
}

fn call_frame(id: &str, step: &Step) -> Bytes {
    let frame = ResidentCallFrame {
        kind: <Gate as Resident>::KIND,
        version: <Gate as Resident>::VERSION,
        id: ResidentId::new(id).unwrap(),
        call: encode_bounded(
            &<Step as kxed::ResidentMessage<Gate>>::into_call(step.clone()),
            64,
        )
        .unwrap(),
        reply_limit: 64,
        hops: 0,
        budget_ms: 10_000,
    };
    encode_bounded(&frame, WIRE_MAX_PAYLOAD).unwrap()
}

fn release_frame(id: &str) -> Bytes {
    let frame = ResidentReleaseFrame {
        kind: <Gate as Resident>::KIND,
        id: ResidentId::new(id).unwrap(),
    };
    encode_bounded(&frame, WIRE_MAX_PAYLOAD).unwrap()
}

fn executed(reply: &[u8]) -> Option<u32> {
    match decode_bounded::<ResidentCallReply>(reply).expect("call reply decodes") {
        ResidentCallReply::Ok(value) => {
            let reply = decode_bounded::<<Gate as Resident>::Reply>(&value).expect("reply decodes");
            <Step as kxed::ResidentMessage<Gate>>::from_reply(reply)
        }
        _ => None,
    }
}

/// session 建立与放置视图达成一致之前，对端可能回 PeerDead、Busy 或 NotOwner，重发 Echo 是安全的。
async fn echo_until_served(caller: &FabricHandle, target: NodeId, id: &str, value: u32) -> u32 {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let frame = call_frame(id, &Step::Echo(value));
        match caller
            .ask(
                Dest::Node(target),
                KIND_RESIDENT_CALL,
                frame,
                Duration::from_secs(5),
            )
            .await
        {
            Ok(reply) => {
                if let Some(value) = executed(&reply) {
                    return value;
                }
            }
            Err(AskErr::PeerDead | AskErr::NoRoute | AskErr::Busy | AskErr::Overloaded) => {}
            Err(other) => panic!("resident call failed before shutdown: {other:?}"),
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the resident owner never served the warm-up call"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_active_resident_keeps_serving_remote_callers_until_resident_drain() {
    let (caller, seed) = start_caller().await;
    let window = Window::default();
    let app = App::new()
        .runtime_config(app_config(seed))
        .plugin(WindowPlugin(window.clone()))
        .start()
        .await
        .expect("app start");
    let target = app
        .state::<FabricHandle>()
        .expect("FabricHandle state")
        .local_id();
    assert_eq!(echo_until_served(&caller, target, "echo", 1).await, 2);
    assert_eq!(echo_until_served(&caller, target, "hold", 0).await, 1);
    let hold = tokio::spawn({
        let caller = caller.clone();
        async move {
            let frame = call_frame("hold", &Step::Hold);
            caller
                .ask(
                    Dest::Node(target),
                    KIND_RESIDENT_CALL,
                    frame,
                    Duration::from_secs(10),
                )
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), window.hold_started.notified())
        .await
        .expect("the held call reached its handler");

    let shutdown = tokio::spawn(app.shutdown());
    let entered = tokio::time::timeout(Duration::from_secs(5), window.drain_entered.notified())
        .await
        .is_ok();
    let echo = caller
        .ask(
            Dest::Node(target),
            KIND_RESIDENT_CALL,
            call_frame("echo", &Step::Echo(5)),
            Duration::from_secs(2),
        )
        .await;
    let release = caller
        .ask(
            Dest::Node(target),
            KIND_RESIDENT_RELEASE,
            release_frame("echo"),
            Duration::from_secs(2),
        )
        .await;
    window.hold_release.notify_one();
    window.drain_release.notify_one();
    let held = hold.await.unwrap();
    let stopped = shutdown.await.unwrap();
    caller.shutdown().await;

    assert!(
        entered,
        "Mailbox drain must not wait for an in-flight resident call"
    );
    match echo {
        Ok(reply) => assert_eq!(executed(&reply), Some(6)),
        Err(error) => {
            panic!("an active resident refused a remote call in the drain window: {error:?}")
        }
    }
    match release {
        Ok(reply) => assert_eq!(
            decode_bounded::<ResidentReleaseReply>(&reply)
                .expect("release reply decodes")
                .outcome,
            ResidentReleaseOutcome::Retained
        ),
        Err(error) => panic!("a release ask was refused in the drain window: {error:?}"),
    }
    match held {
        Ok(reply) => assert_eq!(executed(&reply), Some(0)),
        Err(error) => panic!("the held call lost its reply: {error:?}"),
    }
    stopped.expect("app shutdown");
}
