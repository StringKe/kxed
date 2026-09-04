//! 服务端主动路径的 Relay 扇出：ClusterRelay 出站 tell、入站受管泵与
//! 本地投递的一跳封顶都在这里；session 扇出见 notify.rs。

mod guard;
mod ingress;

pub(crate) use guard::spawn_cluster_guard;
pub(crate) use ingress::spawn_relay_ingress;

use super::forward::{
    LivewireForward, LwHeader, LwOp, LwRelay, LwRelayBody, LwRelayDelivery, LwRelayTarget,
    RelaySequencer, StreamStage, LW_INLINE_BYTES,
};
use crate::runtime::metrics::livewire::LivewireMetrics;
use crate::FabricHandle;
use bytes::Bytes;
use kxed_fabric::{Dest, EnvelopeParts, Reject, KIND_LIVEWIRE};
use kxed_livewire::{ClusterRelay, RelayFrame, RelayTarget, Viewer};
use std::sync::Arc;

tokio::task_local! {
    /// 入站 Relay 引发的本地投递正在本 task 内执行：一跳封顶，本机投递绝不再
    /// 扇出，否则 N 个节点互相转发会形成指数级投递风暴。
    static RELAY_INGRESS: ();
}

/// 注入 engine 的 ClusterRelay：本地投递完成后把 RelayFrame 序列化并向每个 live
/// peer tell。小载荷内联直发，超过 LW_INLINE_BYTES 的载荷按 peer 暂存进本机
/// StreamStage，由接收侧用 Fetch ask 拉回（与 reply 溢出共用同一条拉取路径）。
pub(crate) fn relay_closure(
    fabric: FabricHandle,
    stage: Arc<StreamStage>,
    metrics: Arc<LivewireMetrics>,
    epoch: [u8; 8],
    sequencer: Arc<RelaySequencer>,
) -> ClusterRelay {
    ClusterRelay::new(move |frame: RelayFrame| {
        if RELAY_INGRESS.try_with(|_| ()).is_ok() {
            return;
        }
        let target = wire_target(&frame.target);
        let label = target_label(&target);
        let Ok(effect) = super::forward::effect_to_value(&frame.delivery.effect) else {
            metrics.record_relay(label, "rejected");
            return;
        };
        let relay = LwRelay {
            // 同一条扇出发给每个 peer 的 seq 相同：接收侧各自比对缺口，
            // 丢帧因此可被发现并补一条 livewire:realtime-lagged。
            seq: sequencer.next(&seq_key(&target)),
            target,
            delivery: LwRelayDelivery {
                effect,
                assets: frame.delivery.assets.descriptors(),
            },
        };
        let payload = match relay.encode() {
            Ok(payload) => Bytes::from(payload),
            Err(_) => {
                metrics.record_relay(label, "rejected");
                return;
            }
        };
        let local = fabric.local_id();
        for peer in fabric
            .live_nodes()
            .into_iter()
            .filter(|node| *node != local)
        {
            let body = if payload.len() <= LW_INLINE_BYTES {
                LwRelayBody::Inline(relay.clone())
            } else {
                match stage.stage(payload.clone()) {
                    Ok((stream, chunks, _)) => LwRelayBody::Stream { stream, chunks },
                    Err(_) => {
                        metrics.record_relay(label, "rejected");
                        continue;
                    }
                }
            };
            let Ok(body_bytes) = serde_json::to_vec(&body) else {
                metrics.record_relay(label, "rejected");
                continue;
            };
            let header = LwHeader::from_viewer(epoch, LwOp::Relay, &Viewer::anonymous());
            let Ok(metadata) = header.encode() else {
                metrics.record_relay(label, "rejected");
                continue;
            };
            let sent = fabric.tell_segmented(
                Dest::Node(peer),
                KIND_LIVEWIRE,
                metadata,
                Bytes::from(body_bytes),
            );
            match sent {
                Ok(()) => metrics.record_relay(label, "sent"),
                Err(_) => metrics.record_relay(label, "rejected"),
            }
        }
    })
}

/// kind 29 的 tell 入口：承载 Relay；WS 代理的 keepalive/回推 tell 由
/// forward 的 socket 分派处理，其余 op 不走 tell。投递交给受管泵，队列满时
/// 整帧丢弃并记 rejected —— relay 本来就是尽力而为的 tell。
pub(crate) fn on_relay_tell(
    forward: Arc<LivewireForward>,
    parts: EnvelopeParts,
) -> Result<(), Reject> {
    let header = LwHeader::decode(parts.metadata()).map_err(|_| Reject::NoRoute)?;
    if header.op != LwOp::Relay {
        return Err(Reject::NoRoute);
    }
    let Some(source) = parts.envelope().source else {
        return Ok(());
    };
    // 无法解码的帧没有可归类的 target，统一记进 topic 桶供告警。
    let Ok(body) = serde_json::from_slice::<LwRelayBody>(parts.envelope().payload.as_ref()) else {
        forward.metrics().record_relay("topic", "rejected");
        return Ok(());
    };
    if forward.relay_tx().try_send((source, body)).is_err() {
        tracing::warn!(target: "kxed::livewire", %source, "livewire relay ingress queue is full");
        forward.metrics().record_relay("topic", "rejected");
    }
    Ok(())
}

/// 重挂成功后的 page 作废广播。Gone 只是活性超时而不是「对端已死」的证明，
/// 原 owner 仍可能持有同一个 page；不广播就要等 resume_ttl 才收敛，期间两份
/// 页面同时存活。tell 是尽力而为，分区期间送不到，边界见 docs/LIVEWIRE.md 8.1。
pub(crate) fn broadcast_retire(forward: &Arc<LivewireForward>, page: &str) {
    let peers = forward.live_peers();
    if peers.is_empty() {
        return;
    }
    let body = LwRelayBody::Retire {
        page: page.to_string(),
    };
    let Ok(payload) = serde_json::to_vec(&body) else {
        return;
    };
    let payload = Bytes::from(payload);
    for peer in peers {
        let outcome = if forward.tell_relay(peer, payload.clone()) {
            "sent"
        } else {
            "rejected"
        };
        forward.metrics().record_relay("all", outcome);
    }
}

pub(crate) fn target_label(target: &LwRelayTarget) -> &'static str {
    match target {
        LwRelayTarget::Topic(_) => "topic",
        LwRelayTarget::All => "all",
    }
}

/// 序号按扇出目标分桶：topic 用 topic 名，All 用一个不可能与 topic 冲突的键。
pub(crate) fn seq_key(target: &LwRelayTarget) -> String {
    match target {
        LwRelayTarget::Topic(topic) => format!("topic:{topic}"),
        LwRelayTarget::All => "all".to_string(),
    }
}

fn wire_target(target: &RelayTarget) -> LwRelayTarget {
    match target {
        RelayTarget::Topic(topic) => LwRelayTarget::Topic(topic.clone()),
        _ => LwRelayTarget::All,
    }
}
