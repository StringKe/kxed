//! 跨节点 `notify` 接收侧测试：视图切换窗口内落到非归属节点的通知恰好转发一跳，超出单跳、解码失败或类型未注册均丢弃并计入指标。

use bytes::Bytes;
use kxed_core::plugin::PluginManager;
use kxed_runtime::fabric::placement::{hrw_winner, key_digest};
use kxed_runtime::fabric::{
    Envelope, FabricHandle, FabricSettings, MailboxHandler, NodeId, ProcessCapabilities,
    KIND_RESIDENT_NOTIFY,
};
use kxed_runtime::resident::{
    decode_bounded, dispatch_notify, encode_bounded, Resident, ResidentCallFrame, ResidentCtx,
    ResidentId, ResidentPlugin, ResidentRegistration, ResidentSettings, WIRE_MAX_PAYLOAD,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::wait_until;

mod support;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Room;

impl Resident for Room {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.notify-room";
    const KEY: u64 = 41_100;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Room)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }
}

inventory::submit! {
    ResidentRegistration {
        key: Room::KEY,
        name: Room::NAME,
        type_path: concat!(module_path!(), "::Room"),
        max_call_bytes: Room::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Room::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Room::IDLE_TIMEOUT,
        erased: kxed_runtime::resident::erased_resident::<Room>,
    }
}

type AskFuture =
    Pin<Box<dyn Future<Output = Result<Bytes, kxed_runtime::fabric::AskHandlerError>> + Send>>;

/// 仅申报托管资格并记录入站 `notify` 帧的裸 Fabric 节点，无需挂载完整 `ResidentPlugin`。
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

fn node_config(seeds: Vec<String>) -> FabricSettings {
    // 传入端口 0 交由内核在 `bind` 时直接分配，避免预留端口与实际绑定之间的并发抢占竞争。
    let cluster_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let gossip_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    FabricSettings {
        node_id: unique_node_id(),
        generation: 1,
        cluster_id: "kxed-resident-notify-tests".to_string(),
        capabilities: ProcessCapabilities::TASK_EXECUTION,
        cluster_bind: cluster_addr,
        gossip_bind: gossip_addr,
        cluster_advertise: cluster_addr,
        gossip_advertise: gossip_addr,
        seeds,
        placement_quorum: 2,
        retire_timeout: Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
        ..FabricSettings::standalone_default()
    }
}

fn id_favoring(winner: NodeId, other: NodeId) -> ResidentId {
    for index in 0..10_000 {
        let candidate = format!("room-{index}");
        if hrw_winner(key_digest(Room::NAME, &candidate), &[winner, other]) == Some(winner) {
            return ResidentId::new(candidate).expect("valid id");
        }
    }
    unreachable!("HRW must favor the winner for some id")
}

fn frame(id: &ResidentId, kind: u64, hops: u8) -> Bytes {
    let frame = ResidentCallFrame {
        kind,
        id: id.clone(),
        call: encode_bounded(&Unit, Room::MAX_ENCODED_CALL_BYTES).unwrap(),
        reply_limit: 0,
        hops,
        budget_ms: 0,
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
        Arc::new(kxed_runtime::fabric::EchoHandler),
    )
    .await
    .expect("boot local fabric");
    local_fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.provide(local_fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(ResidentSettings {
            placement_lease_renew_interval: Duration::from_millis(50),
            ..ResidentSettings::default()
        }))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager
        .app_state()
        .require::<kxed_runtime::resident::ResidentService>()
        .unwrap();
    wait_until(
        || {
            let hosts = local_fabric.resident_hosts();
            hosts.len() == 2 && !hosts.is_degraded()
        },
        "local process reaching quorum with the owner",
    )
    .await;
    // 等待进程级租约完成首次刷新（`primed`），避免测试帧落入启动就绪窗口。
    wait_until(
        || {
            let placement = service.placement_metrics_snapshot();
            placement.candidates == 2 && placement.primed && !placement.degraded
        },
        "placement view priming with both candidates",
    )
    .await;

    let foreign_id = id_favoring(owner_fabric.local_id(), local_fabric.local_id());
    dispatch_notify(service.clone(), frame(&foreign_id, Room::KEY, 0)).expect("first hop");
    wait_until(
        || !recorder.frames.lock().unwrap().is_empty(),
        "owner receiving the forwarded notify",
    )
    .await;
    let forwarded = recorder.frames.lock().unwrap().remove(0);
    assert_eq!(forwarded.hops, 1);
    assert_eq!(forwarded.id, foreign_id);
    wait_until(
        || service.metrics_snapshot().notify_forward_total == 1,
        "forward being counted",
    )
    .await;

    // 达到单跳转发上限仍未命中本地归属时直接丢弃并计入 `notify_drop_relocated`。
    let relocated = dispatch_notify(service.clone(), frame(&foreign_id, Room::KEY, 1));
    assert!(relocated.is_err());
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.notify_drop_relocated, 1);
    assert!(recorder.frames.lock().unwrap().is_empty());

    let unregistered = dispatch_notify(service.clone(), frame(&foreign_id, 41_199, 0));
    assert!(unregistered.is_err());
    let garbage = dispatch_notify(service.clone(), Bytes::from_static(b"\xff\xff not a frame"));
    assert!(garbage.is_err());
    assert_eq!(service.metrics_snapshot().notify_drop_total, 3);
    assert_eq!(service.metrics_snapshot().notify_forward_total, 1);

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    local_fabric.shutdown().await;
    owner_fabric.shutdown().await;
}
