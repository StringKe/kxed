//! 服务端主动路径的 Relay 扇出：ClusterRelay 出站 tell、入站受管泵与
//! 本地投递的一跳封顶都在这里；session 扇出见 notify.rs。

mod guard;
mod ingress;

pub(crate) use guard::spawn_cluster_guard;
pub(crate) use ingress::spawn_relay_ingress;

use super::forward::{
    LcHeader, LcOp, LcRelay, LcRelayBody, LcRelayDelivery, LcRelayTarget, LivecellForward,
    RelaySequencer, StreamStage, LC_INLINE_BYTES,
};
use crate::mesh::{LivecellMesh, MeshInbound};
use crate::metrics::LivecellMetrics;
use bytes::Bytes;
use kxed_core::Reject;
use kxed_livecell::{ClusterRelay, RelayFrame, RelayTarget, Viewer};
use std::sync::Arc;

tokio::task_local! {
    /// 入站 Relay 引发的本地投递正在本 task 内执行：一跳封顶，本机投递绝不再
    /// 扇出，否则 N 个节点互相转发会形成指数级投递风暴。
    static RELAY_INGRESS: ();
}

/// 注入 engine 的 ClusterRelay：本地投递完成后把 RelayFrame 序列化并向每个 live
/// peer tell。小载荷内联直发，超过 LC_INLINE_BYTES 的载荷按 peer 暂存进本机
/// StreamStage，由接收侧用 Fetch ask 拉回（与 reply 溢出共用同一条拉取路径）。
pub(crate) fn relay_closure(
    mesh: Arc<dyn LivecellMesh>,
    stage: Arc<StreamStage>,
    metrics: Arc<LivecellMetrics>,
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
        let relay = LcRelay {
            // 同一条扇出发给每个 peer 的 seq 相同：接收侧各自比对缺口，
            // 丢帧因此可被发现并补一条 livecell:realtime-lagged。
            seq: sequencer.next(&seq_key(&target)),
            target,
            delivery: LcRelayDelivery {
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
        let header = LcHeader::from_viewer(epoch, LcOp::Relay, &Viewer::anonymous());
        let Ok(metadata) = header.encode() else {
            metrics.record_relay(label, "rejected");
            return;
        };
        // 内联载荷对每个 peer 字节相同，只序列化一次；暂存载荷每个 peer 各占一条
        // 暂存条目，body 只能逐个生成。
        let inline = if payload.len() <= LC_INLINE_BYTES {
            match serde_json::to_vec(&LcRelayBody::Inline(relay)) {
                Ok(bytes) => Some(Bytes::from(bytes)),
                Err(_) => {
                    metrics.record_relay(label, "rejected");
                    return;
                }
            }
        } else {
            None
        };
        let local = mesh.local_owner();
        for peer in mesh
            .live_owners()
            .into_iter()
            .filter(|owner| *owner != local)
        {
            let body_bytes = match &inline {
                Some(bytes) => bytes.clone(),
                None => match staged_body(&stage, &payload) {
                    Some(bytes) => bytes,
                    None => {
                        metrics.record_relay(label, "rejected");
                        continue;
                    }
                },
            };
            let sent = mesh.tell(peer, metadata.clone(), body_bytes);
            match sent {
                Ok(()) => metrics.record_relay(label, "sent"),
                Err(_) => metrics.record_relay(label, "rejected"),
            }
        }
    })
}

fn staged_body(stage: &StreamStage, payload: &Bytes) -> Option<Bytes> {
    let (stream, chunks, _) = stage.stage(payload.clone()).ok()?;
    serde_json::to_vec(&LcRelayBody::Stream { stream, chunks })
        .ok()
        .map(Bytes::from)
}

/// 会话 kind 的 tell 入口：承载 Relay；WS 代理的 keepalive/回推 tell 由
/// forward 的 socket 分派处理，其余 op 不走 tell。投递交给受管泵，队列满时
/// 整帧丢弃并记 rejected —— relay 本来就是尽力而为的 tell。
pub(crate) fn on_relay_tell(
    forward: Arc<LivecellForward>,
    inbound: MeshInbound,
) -> Result<(), Reject> {
    let header = LcHeader::decode(inbound.header()).map_err(|_| Reject::NoRoute)?;
    if header.op != LcOp::Relay {
        return Err(Reject::NoRoute);
    }
    let Some(source) = inbound.source() else {
        return Ok(());
    };
    // 无法解码的帧没有可归类的 target，统一记进 topic 桶供告警。
    let Ok(body) = serde_json::from_slice::<LcRelayBody>(inbound.payload().as_ref()) else {
        forward.metrics().record_relay("topic", "rejected");
        return Ok(());
    };
    if forward
        .relay_tx()
        .try_send((source, header.epoch, body))
        .is_err()
    {
        tracing::warn!(target: "kxed::livecell", %source, "livecell relay ingress queue is full");
        forward.metrics().record_relay("topic", "rejected");
    }
    Ok(())
}

/// 重挂成功后的 page 作废广播。Gone 只是活性超时而不是「对端已死」的证明，
/// 原 owner 仍可能持有同一个 page；不广播就要等 resume_ttl 才收敛，期间两份
/// 页面同时存活。tell 是尽力而为，分区期间送不到，边界见 docs/LIVECELL.md 8.1。
pub(crate) fn broadcast_retire(forward: &Arc<LivecellForward>, page: &str, session: &str) {
    let peers = forward.live_peers();
    if peers.is_empty() {
        return;
    }
    let body = LcRelayBody::Retire {
        page: page.to_string(),
        session: session.to_string(),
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
        forward.metrics().record_relay("retire", outcome);
    }
}

pub(crate) fn target_label(target: &LcRelayTarget) -> &'static str {
    match target {
        LcRelayTarget::Topic(_) => "topic",
        LcRelayTarget::All => "all",
    }
}

/// 序号按扇出目标分桶：topic 用 topic 名，All 用一个不可能与 topic 冲突的键。
pub(crate) fn seq_key(target: &LcRelayTarget) -> String {
    match target {
        LcRelayTarget::Topic(topic) => format!("topic:{topic}"),
        LcRelayTarget::All => "all".to_string(),
    }
}

fn wire_target(target: &RelayTarget) -> LcRelayTarget {
    match target {
        RelayTarget::Topic(topic) => LcRelayTarget::Topic(topic.clone()),
        _ => LcRelayTarget::All,
    }
}
