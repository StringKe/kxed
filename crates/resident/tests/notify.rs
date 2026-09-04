//! 跨节点 notify 的接收侧合同：notify 是 at-most-once。视图切换窗口内落到非
//! owner 的 notify 恰好转发一跳（真实 gossip + 真实 `tell_acked`），第二跳仍
//! 不是 owner 则丢弃并计数；解码失败与未声明的 kind 同样只在指标里留下痕迹。

use bytes::Bytes;
use kxed_core::plugin::PluginManager;
use kxed_fabric::placement::{hrw_winner, key_digest};
use kxed_fabric::{
    Envelope, FabricConfig, FabricHandle, MailboxHandler, NodeCapabilities, NodeId,
    KIND_RESIDENT_NOTIFY,
};
use kxed_resident::{
    decode_bounded, dispatch_notify, encode_bounded, Resident, ResidentCallFrame, ResidentCtx,
    ResidentDecl, ResidentFuture, ResidentId, ResidentPlugin, ResidentSettings, WIRE_MAX_PAYLOAD,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Room;

impl Resident for Room {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.notify-room";
    const KIND: u16 = 41_100;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Room) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

inventory::submit! {
    ResidentDecl {
        kind: Room::KIND,
        namespace: Room::NAMESPACE,
        type_path: concat!(module_path!(), "::Room"),
        version: Room::VERSION,
        max_call_bytes: Room::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Room::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Room::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Room>,
    }
}

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, kxed_fabric::AskHandlerError>> + Send>>;

/// 记录收到的 notify 帧的裸 fabric 节点：它只需要在 gossip 里申报 hosting 并
/// 成为某些 key 的 HRW 赢家，不需要真的运行 `ResidentPlugin`。
struct RecordingOwner {
    frames: Mutex<Vec<ResidentCallFrame>>,
}

impl MailboxHandler for RecordingOwner {
    fn on_tell(&self, envelope: Envelope) {
        if envelope.kind == KIND_RESIDENT_NOTIFY {
            if let Ok(frame) = decode_bounded::<ResidentCallFrame>(&envelope.payload) {
                self.frames.lock().unwrap().push(frame);
            }
        }
    }

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        Box::pin(async { Ok(Bytes::new()) })
    }
}

fn unique_node_id() -> NodeId {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NodeId(u128::from(NEXT.fetch_add(1, Ordering::Relaxed)))
}

fn node_config(seeds: Vec<String>) -> FabricConfig {
    // 端口交给内核在 bind 时选：先预留再 bind 会在两步之间留一个窗口，
    // 并行用例可能抢到同一个号，boot 随机以 AddrInUse 失败。
    let cluster_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let gossip_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    FabricConfig {
        node_id: unique_node_id(),
        generation: 1,
        cluster_id: "kxed-resident-notify-tests".to_string(),
        capabilities: NodeCapabilities::TASK_EXECUTION,
        cluster_bind: cluster_addr,
        gossip_bind: gossip_addr,
        cluster_advertise: cluster_addr,
        gossip_advertise: gossip_addr,
        seeds,
        placement_quorum: 2,
        retire_deadline: Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    }
}

async fn wait_until(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} did not happen before the deadline"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn id_favoring(winner: NodeId, other: NodeId) -> ResidentId {
    for index in 0..10_000 {
        let candidate = format!("room-{index}");
        if hrw_winner(key_digest(Room::NAMESPACE, &candidate), &[winner, other]) == Some(winner) {
            return ResidentId::new(candidate).expect("valid id");
        }
    }
    unreachable!("HRW must favor the winner for some id")
}

fn frame(id: &ResidentId, kind: u16, hops: u8) -> Bytes {
    let frame = ResidentCallFrame {
        kind,
        version: Room::VERSION,
        id: id.clone(),
        call: encode_bounded(&Unit, Room::MAX_ENCODED_CALL_BYTES).unwrap(),
        reply_limit: 0,
        hops,
    };
    encode_bounded(&frame, WIRE_MAX_PAYLOAD).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreign_notify_is_forwarded_exactly_one_hop_and_every_drop_is_counted() {
    let recorder = Arc::new(RecordingOwner {
        frames: Mutex::new(Vec::new()),
    });
    let owner_fabric = FabricHandle::boot(node_config(Vec::new()), recorder.clone())
        .await
        .expect("boot owner fabric");
    owner_fabric.set_resident_hosting(true);
    let local_fabric = FabricHandle::boot(
        node_config(vec![owner_fabric.gossip_advertise().unwrap().to_string()]),
        Arc::new(kxed_fabric::EchoHandler),
    )
    .await
    .expect("boot local fabric");
    local_fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.provide(local_fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(ResidentSettings {
            placement_lease_tick: Duration::from_millis(50),
            ..ResidentSettings::default()
        }))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager
        .app_state()
        .require::<kxed_resident::ResidentService>()
        .unwrap();
    wait_until(
        || {
            let hosts = local_fabric.resident_hosts();
            hosts.len() == 2 && !hosts.degraded()
        },
        "local process reaching quorum with the owner",
    )
    .await;
    // 视图健康还不够：进程级租约要先刷新过一次（`primed`），归属判定才有第一
    // 份结论。少了这一条，下面的帧会落进「还不知道自己是不是 owner」的窗口。
    wait_until(
        || {
            let placement = service.placement_metrics_snapshot();
            placement.candidates == 2 && placement.primed && !placement.degraded
        },
        "placement view priming with both candidates",
    )
    .await;

    let foreign_id = id_favoring(owner_fabric.local_id(), local_fabric.local_id());
    dispatch_notify(service.clone(), frame(&foreign_id, Room::KIND, 0)).expect("first hop");
    wait_until(
        || !recorder.frames.lock().unwrap().is_empty(),
        "owner receiving the forwarded notify",
    )
    .await;
    let forwarded = recorder.frames.lock().unwrap().remove(0);
    assert_eq!(forwarded.hops, 1);
    assert_eq!(forwarded.id, foreign_id);
    wait_until(
        || service.metrics_snapshot().notify_forwarded == 1,
        "forward being counted",
    )
    .await;

    // 第二跳仍然不是 owner：不再转发，丢弃并计数。
    let relocated = dispatch_notify(service.clone(), frame(&foreign_id, Room::KIND, 1));
    assert!(relocated.is_err());
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.notify_dropped_relocated, 1);
    assert!(recorder.frames.lock().unwrap().is_empty());

    let unregistered = dispatch_notify(service.clone(), frame(&foreign_id, 41_199, 0));
    assert!(unregistered.is_err());
    let garbage = dispatch_notify(service.clone(), Bytes::from_static(b"\xff\xff not a frame"));
    assert!(garbage.is_err());
    assert_eq!(service.metrics_snapshot().notify_dropped_total, 3);
    assert_eq!(service.metrics_snapshot().notify_forwarded, 1);

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    local_fabric.shutdown().await;
    owner_fabric.shutdown().await;
}
