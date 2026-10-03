//! 慢实体压满 owner 侧 Fabric 入站 ask 额度时，同一 peer 的其他实体 call 与接管握手仍要按时得到回答。
//! `ACTIVE` 是进程级单例，两段场景共用一个 `ResidentPlugin`，放在同一个用例里。

use bytes::Bytes;
use kxed_core::plugin::PluginManager;
use kxed_fabric::placement::{hrw_winner, key_digest};
use kxed_fabric::{
    AskErr, AskHandlerError, Dest, Envelope, FabricConfig, FabricHandle, MailboxHandler,
    NodeCapabilities, NodeId, KIND_RESIDENT_CALL, KIND_RESIDENT_RELEASE,
};
use kxed_resident::{
    decode_bounded, dispatch_call, dispatch_release, encode_bounded, Resident, ResidentCallFrame,
    ResidentCallReply, ResidentCtx, ResidentDecl, ResidentFuture, ResidentId, ResidentPlugin,
    ResidentReleaseFrame, ResidentReleaseOutcome, ResidentReleaseReply, ResidentService,
    ResidentSettings, WIRE_MAX_PAYLOAD,
};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use support::wait_until;
use tokio::time::Instant;

mod support;

const CALL_TIMEOUT: Duration = Duration::from_secs(2);
const SLOW_MILLIS: u64 = 2_500;

struct Pace;

impl Resident for Pace {
    type Call = u64;
    type Reply = u64;
    type Error = String;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-saturation";
    const KIND: u16 = 41_100;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 16;
    const MAX_ENCODED_REPLY_BYTES: usize = 16;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async { Ok(Pace) })
    }

    fn handle<'a>(
        &'a mut self,
        millis: u64,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<u64, String>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(millis)).await;
            Ok(millis)
        })
    }
}

inventory::submit! {
    ResidentDecl {
        kind: Pace::KIND,
        namespace: Pace::NAMESPACE,
        type_path: concat!(module_path!(), "::Pace"),
        version: Pace::VERSION,
        max_call_bytes: Pace::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Pace::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Pace::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Pace>,
    }
}

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

/// 调用方节点只参与放置视图、不运行 `ResidentService`；owner 冷激活握手问到它时回 `Absent`。
struct Caller;

impl MailboxHandler for Caller {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, envelope: Envelope) -> AskFuture {
        let reply = (envelope.kind == KIND_RESIDENT_RELEASE).then(|| {
            let absent = ResidentReleaseReply::new(ResidentReleaseOutcome::Absent, 0);
            encode_bounded(&absent, WIRE_MAX_PAYLOAD).expect("reply fits")
        });
        Box::pin(async move { reply.ok_or_else(|| AskHandlerError::Handler(Bytes::new())) })
    }
}

/// owner 节点的入站分发，与 facade 的 `resident_routes` 一致。
#[derive(Default)]
struct Routes(OnceLock<Arc<ResidentService>>);

impl MailboxHandler for Routes {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, envelope: Envelope) -> AskFuture {
        let service = self.0.get().cloned();
        Box::pin(async move {
            match (envelope.kind, service) {
                (KIND_RESIDENT_CALL, Some(service)) => {
                    Ok(dispatch_call(service, envelope.payload).await)
                }
                (KIND_RESIDENT_RELEASE, Some(service)) => {
                    Ok(dispatch_release(service, envelope.payload).await)
                }
                _ => Err(AskHandlerError::Handler(Bytes::new())),
            }
        })
    }
}

fn node_config(seeds: Vec<String>) -> FabricConfig {
    static NEXT: AtomicU64 = AtomicU64::new(9_000);
    let any: SocketAddr = "127.0.0.1:0".parse().unwrap();
    FabricConfig {
        node_id: NodeId(u128::from(NEXT.fetch_add(1, Ordering::Relaxed))),
        generation: 1,
        cluster_id: "kxed-resident-inbound-saturation".to_string(),
        capabilities: NodeCapabilities::TASK_EXECUTION,
        cluster_bind: any,
        gossip_bind: any,
        cluster_advertise: any,
        gossip_advertise: any,
        seeds,
        placement_quorum: 2,
        retire_deadline: Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    }
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_tick: Duration::from_millis(50),
        placement_lease_ttl: Duration::from_secs(1),
        placement_claim_grace: Duration::from_millis(200),
        placement_release_timeout: Duration::from_millis(300),
        call_timeout: CALL_TIMEOUT,
        deactivate_timeout: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

fn ids_owned_by(owner: NodeId, other: NodeId) -> impl Iterator<Item = ResidentId> {
    (0..100_000)
        .map(|index| format!("pace-{index}"))
        .filter(move |id| {
            hrw_winner(key_digest(Pace::NAMESPACE, id), &[owner, other]) == Some(owner)
        })
        .map(|id| ResidentId::new(id).expect("valid id"))
}

async fn activate(owner: &Arc<ResidentService>, id: &ResidentId) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while owner.of::<Pace>(id.clone()).call(0).await.is_err() {
        assert!(
            Instant::now() < deadline,
            "the owner never activated {id:?}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn remote_call(
    caller: &FabricHandle,
    owner: NodeId,
    id: &ResidentId,
    millis: u64,
) -> impl Future<Output = Result<ResidentCallReply, AskErr>> + Send + 'static {
    let frame = ResidentCallFrame {
        kind: Pace::KIND,
        version: Pace::VERSION,
        id: id.clone(),
        call: encode_bounded(&millis, WIRE_MAX_PAYLOAD).unwrap(),
        reply_limit: Pace::MAX_ENCODED_REPLY_BYTES as u32,
        hops: 0,
        budget_ms: CALL_TIMEOUT.as_millis() as u64,
    };
    let payload = encode_bounded(&frame, WIRE_MAX_PAYLOAD).unwrap();
    let ask = caller.ask(Dest::Node(owner), KIND_RESIDENT_CALL, payload, CALL_TIMEOUT);
    async move {
        ask.await
            .map(|reply| decode_bounded::<ResidentCallReply>(&reply).expect("call reply"))
    }
}

fn flood(
    caller: &FabricHandle,
    owner: NodeId,
    ids: &[ResidentId],
    per_id: usize,
) -> Vec<tokio::task::JoinHandle<Result<ResidentCallReply, AskErr>>> {
    ids.iter()
        .flat_map(|id| (0..per_id).map(move |_| id))
        .map(|id| tokio::spawn(remote_call(caller, owner, id, SLOW_MILLIS)))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_entity_neither_blocks_other_entities_nor_the_release_handshake() {
    let settings = settings();
    assert_eq!(settings.validate(), Ok(()));
    let caller = FabricHandle::boot(node_config(Vec::new()), Arc::new(Caller))
        .await
        .expect("boot caller fabric");
    caller.set_resident_hosting(true);
    let routes = Arc::new(Routes::default());
    let seeds = vec![caller.gossip_advertise().unwrap().to_string()];
    let owner_fabric = FabricHandle::boot(node_config(seeds), routes.clone())
        .await
        .expect("boot owner fabric");
    owner_fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.provide(owner_fabric.clone()).unwrap();
    manager.register(ResidentPlugin::new(settings)).unwrap();
    manager.boot().await.unwrap();
    let owner = manager.app_state().require::<ResidentService>().unwrap();
    assert!(routes.0.set(owner.clone()).is_ok());
    let converged = || {
        [&caller, &owner_fabric].iter().all(|fabric| {
            let hosts = fabric.resident_hosts();
            hosts.len() == 2 && !hosts.degraded()
        })
    };
    wait_until(converged, Duration::from_secs(10), "both hosts agreeing").await;

    let owner_id = owner_fabric.local_id();
    let caller_id = caller.local_id();
    let owned: Vec<ResidentId> = ids_owned_by(owner_id, caller_id).take(9).collect();
    for id in &owned {
        activate(&owner, id).await;
    }

    // 一个慢实体收到 24 个远端 call：超出单实体在途上限的就地 Busy，其余实体的快 call 不排在它后面。
    let slow = flood(&caller, owner_id, &owned[..1], 24);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = Instant::now();
    let fast = remote_call(&caller, owner_id, &owned[1], 0).await;
    let elapsed = started.elapsed();
    assert_eq!(
        fast,
        Ok(ResidentCallReply::Ok(encode_bounded(&0u64, 16).unwrap()))
    );
    assert!(
        elapsed < CALL_TIMEOUT / 2,
        "fast call took {elapsed:?} behind a slow entity"
    );
    let mut busy = 0;
    for call in slow {
        if call.await.unwrap() == Ok(ResidentCallReply::Busy) {
            busy += 1;
        }
    }
    assert!(
        busy >= 20,
        "only {busy} of 24 calls were refused at the entity limit"
    );
    assert!(owner.metrics_snapshot().mailbox_reject_remote_calls >= 20);

    // 七个慢实体各 4 个 call 占满这条 session 上 Resident call 的额度，release 询问仍立即得到结论。
    let saturating = flood(&caller, owner_id, &owned[2..], 4);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let foreign = ids_owned_by(caller_id, owner_id).next().unwrap();
    let release = ResidentReleaseFrame {
        kind: Pace::KIND,
        id: foreign,
    };
    let payload = encode_bounded(&release, WIRE_MAX_PAYLOAD).unwrap();
    let started = Instant::now();
    let answered = caller
        .ask(
            Dest::Node(owner_id),
            KIND_RESIDENT_RELEASE,
            payload,
            CALL_TIMEOUT,
        )
        .await
        .expect("release handshake answered instead of timing out");
    let elapsed = started.elapsed();
    let reply: ResidentReleaseReply = decode_bounded(&answered).unwrap();
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Absent);
    assert!(
        elapsed < CALL_TIMEOUT / 2,
        "release answered after {elapsed:?}"
    );
    for call in saturating {
        let _ = call.await.unwrap();
    }

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    owner_fabric.shutdown().await;
    caller.shutdown().await;
}
