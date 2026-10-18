//! 服务端主动路径的 Relay 扇出：ClusterRelay 出站 tell、入站受管泵与
//! 本地投递的一跳封顶都在这里；会话通知的扇出与通知动作转交见 `notify` 模块。

mod admit;
#[cfg(test)]
mod admit_tests;
mod guard;
mod ingress;
mod markup;
#[cfg(test)]
mod markup_tests;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use guard::spawn_cluster_guard;
pub(crate) use ingress::spawn_relay_ingress;
#[cfg(any(feature = "sdui", feature = "fuzz"))]
pub(crate) use markup::check_markup;

use super::forward::{
    LcHeader, LcOp, LcRelay, LcRelayBody, LcRelayDelivery, LcRelayTarget, LivecellForward,
    RelayInbound, RelaySequencer, StreamStage, LC_INLINE_BYTES,
};
use crate::mesh::{LivecellMesh, MeshInbound, OwnerId};
use crate::metrics::LivecellMetrics;
use bytes::Bytes;
use kxed_core::Reject;
use kxed_livecell::{ClusterRelay, RelayFrame, RelayTarget, Viewer};
use std::sync::Arc;
use tokio::sync::mpsc;

tokio::task_local! {
    /// 入站 Relay 引发的本地投递正在本 task 内执行：一跳封顶，本机投递绝不再
    /// 扇出，否则 N 个节点互相转发会形成指数级投递风暴。
    static RELAY_INGRESS: ();
}

/// 注入 engine 的 ClusterRelay：本地投递完成后把 RelayFrame 序列化并向每个 live
/// peer tell。小载荷内联直发，超过 LC_INLINE_BYTES 的载荷在本机 StreamStage 的
/// relay 预算里暂存一份，全部 peer 共用同一个 stream 用 Fetch ask 拉回。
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
        fan_out(&*mesh, &stage, &metrics, epoch, &sequencer, frame);
    })
}

fn fan_out(
    mesh: &dyn LivecellMesh,
    stage: &StreamStage,
    metrics: &LivecellMetrics,
    epoch: [u8; 8],
    sequencer: &RelaySequencer,
    frame: RelayFrame,
) {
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
    let local = mesh.local_owner();
    let peers: Vec<_> = mesh
        .live_owners()
        .into_iter()
        .filter(|owner| *owner != local)
        .collect();
    if peers.is_empty() {
        return;
    }
    let (body, staged) = if payload.len() <= LC_INLINE_BYTES {
        (serde_json::to_vec(&LcRelayBody::Inline(relay)).ok(), None)
    } else {
        match stage.stage_relay(payload, peers.len()) {
            Ok((stream, chunks, _)) => (
                serde_json::to_vec(&LcRelayBody::Stream { stream, chunks }).ok(),
                Some(stream),
            ),
            Err(_) => (None, None),
        }
    };
    let Some(body) = body.map(Bytes::from) else {
        if let Some(stream) = staged {
            for _ in &peers {
                stage.forfeit(stream);
            }
        }
        for _ in &peers {
            metrics.record_relay(label, "rejected");
        }
        return;
    };
    for peer in peers {
        match mesh.tell(peer, metadata.clone(), body.clone()) {
            Ok(()) => metrics.record_relay(label, "sent"),
            Err(_) => {
                if let Some(stream) = staged {
                    stage.forfeit(stream);
                }
                metrics.record_relay(label, "rejected");
            }
        }
    }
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
    let tx = forward.relay_tx();
    match enqueue_relay(&tx, source, header.epoch, inbound.payload().as_ref()) {
        RelayEnqueue::Queued => {}
        RelayEnqueue::Full => {
            if let Some(suppressed) = forward.relay_warnings().admit() {
                tracing::warn!(target: "kxed::livecell", %source, suppressed, "livecell relay ingress queue is full");
            }
            forward.metrics().record_relay("topic", "rejected");
        }
        // 无法解码的帧没有可归类的 target，统一记进 topic 桶供告警。
        RelayEnqueue::Malformed => forward.metrics().record_relay("topic", "rejected"),
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum RelayEnqueue {
    Queued,
    Full,
    Malformed,
}

/// 先占队列位再解析：队列满时整帧丢弃，满载下不为注定丢弃的帧付反序列化代价。
fn enqueue_relay(
    tx: &mpsc::Sender<RelayInbound>,
    source: OwnerId,
    epoch: [u8; 8],
    payload: &[u8],
) -> RelayEnqueue {
    let Ok(permit) = tx.try_reserve() else {
        return RelayEnqueue::Full;
    };
    match serde_json::from_slice::<LcRelayBody>(payload) {
        Ok(body) => {
            permit.send((source, epoch, body));
            RelayEnqueue::Queued
        }
        Err(_) => RelayEnqueue::Malformed,
    }
}

/// 重挂成功后的 page 作废广播。Gone 只是活性超时而不是「对端已死」的证明，
/// 原 owner 仍可能持有同一个 page；不广播就要等 resume_idle_timeout 才收敛，期间两份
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
