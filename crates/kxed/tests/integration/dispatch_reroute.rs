//! 选中的执行进程拒收 dispatch 而本机不能执行时，调用方排除它、把同一请求改投给其余候选，调用照常成功。
//! 拒收用 schema 不匹配制造：它与未送达（PeerDead、NoRoute、Closed）走同一段排除与重选，后者的判定由单测覆盖。

use bytes::Bytes;
use kxed::__private::{DispatchReply, DISPATCH_KIND};
use kxed::app::AppCtxAccess as _;
use kxed::config::ConfigLoader;
use kxed::{dispatch, App, AppErr};
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, FabricHandle, FabricSettings, MailboxHandler, NodeId,
    ProcessCapabilities, TaskAdmissionGates,
};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[dispatch]
async fn reroute_probe(_ctx: &kxed::AppCtx, value: u32) -> Result<u32, AppErr> {
    Ok(value + 1)
}

type Reply = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

#[derive(Default)]
struct Refusing {
    hit: AtomicBool,
}

impl MailboxHandler for Refusing {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, envelope: Envelope) -> Reply {
        if envelope.kind == DISPATCH_KIND {
            self.hit.store(true, Ordering::SeqCst);
        }
        let refusal = Bytes::from_static(b"dispatch schema mismatch");
        Box::pin(async move { Err(AskHandlerError::Handler(refusal)) })
    }
}

struct Answering;

impl MailboxHandler for Answering {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> Reply {
        let reply = kxed::__private::payload_bytes(&DispatchReply::<u32, String>::Ok(42));
        Box::pin(async move { reply.map_err(|_| AskHandlerError::TooLarge) })
    }
}

async fn executor(
    node: u128,
    seeds: Vec<String>,
    handler: Arc<dyn MailboxHandler>,
) -> FabricHandle {
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricSettings {
        node_id: NodeId(node),
        generation: 1,
        cluster_id: crate::support::cluster_id(),
        capabilities: ProcessCapabilities::TASK_EXECUTION,
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        placement_quorum: 2,
        retire_timeout: Duration::from_secs(3),
        seeds,
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
        ..FabricSettings::standalone_default()
    };
    let fabric = FabricHandle::boot(config, handler)
        .await
        .expect("executor boot");
    fabric.set_task_admission_gates(TaskAdmissionGates::EXTERNAL_ROOT);
    assert!(fabric.set_work_intake(|| true));
    fabric
}

fn caller_config(seed: String) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("fabric.cluster.id", crate::support::cluster_id())
        .unwrap()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.allow_process_local", ["task_storage"])
        .unwrap()
        .with_override("tasks.execution.enabled", false)
        .unwrap()
        .with_override("residents.hosting.enabled", false)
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
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dispatch_refused_by_its_target_is_rerouted_to_another_executor() {
    let refusing = Arc::new(Refusing::default());
    let first = executor(0x0A01, Vec::new(), refusing.clone()).await;
    let seed = first.gossip_advertise().expect("gossip bound").to_string();
    let second = executor(0x0A02, vec![seed.clone()], Arc::new(Answering)).await;
    let caller = App::new()
        .config(caller_config(seed))
        .start()
        .await
        .expect("caller start");
    let fabric = caller.state::<FabricHandle>().expect("FabricHandle state");
    let candidates = [first.local_id(), second.local_id()];
    let converged = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while fabric
        .eligible_task_load_snapshot()
        .iter()
        .filter(|(node, _)| candidates.contains(node))
        .count()
        < 2
    {
        assert!(
            tokio::time::Instant::now() < converged,
            "both executors never became dispatch candidates"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while !refusing.hit.load(Ordering::SeqCst) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no dispatch ever reached the refusing executor"
        );
        let result = reroute_probe(caller.app(), 41).await;
        assert_eq!(result.expect("every call is answered, rerouted or not"), 42);
    }

    caller.shutdown().await.expect("caller shutdown");
    second.shutdown().await;
    first.shutdown().await;
}
