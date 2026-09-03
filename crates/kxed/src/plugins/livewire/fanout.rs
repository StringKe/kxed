//! 服务端主动路径的 Relay 扇出：ClusterRelay 出站 tell、入站 tell 落地与
//! 本地投递的一跳封顶都在这里；session 扇出见 notify.rs。

use super::forward::{
    assets_from_descriptors, effect_from_value, effect_to_value, LivewireForward, LwHeader, LwOp,
    LwRelay, LwRelayBody, LwRelayDelivery, LwRelayTarget, LwReply, StreamStage, LW_INLINE_BYTES,
};
use crate::runtime::metrics::livewire::LivewireMetrics;
use crate::FabricHandle;
use bytes::Bytes;
use kxed_fabric::{Dest, EnvelopeParts, NodeId, Reject, KIND_LIVEWIRE};
use kxed_livewire::{ClusterRelay, Effect, Html, RelayFrame, RelayTarget, Viewer};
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
) -> ClusterRelay {
    ClusterRelay::new(move |frame: RelayFrame| {
        if RELAY_INGRESS.try_with(|_| ()).is_ok() {
            return;
        }
        let target = wire_target(&frame.target);
        let label = target_label(&target);
        let Ok(effect) = effect_to_value(&frame.delivery.effect) else {
            metrics.record_relay(label, "rejected");
            return;
        };
        let relay = LwRelay {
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
/// forward 的 socket 分派处理，其余 op 不走 tell。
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
    tokio::spawn(async move { deliver_relayed(forward, source, body).await });
    Ok(())
}

async fn deliver_relayed(forward: Arc<LivewireForward>, source: NodeId, body: LwRelayBody) {
    let metrics = forward.metrics();
    let relay = match reassemble_relay(&forward, source, body).await {
        Ok(relay) => relay,
        Err(()) => {
            metrics.record_relay("topic", "rejected");
            return;
        }
    };
    let label = target_label(&relay.target);
    let Ok(effect) = effect_from_value(relay.delivery.effect) else {
        metrics.record_relay(label, "rejected");
        return;
    };
    let runtime = forward.runtime().clone();
    let assets = assets_from_descriptors(&runtime, &relay.delivery.assets);
    let delivery = RELAY_INGRESS.scope((), async move {
        match relay.target {
            LwRelayTarget::Topic(topic) => match effect {
                Effect::Morph {
                    target: selector,
                    html,
                } => {
                    let html = Html::trusted(html).with_assets(&assets);
                    runtime.realtime(&topic, selector, html).await
                }
                effect => runtime.push(&topic, effect).await,
            },
            LwRelayTarget::All => runtime.broadcast(effect),
        }
    });
    match delivery.await {
        Ok(_) => metrics.record_relay(label, "delivered"),
        Err(_) => metrics.record_relay(label, "rejected"),
    }
}

/// Inline 直接解码；Stream 按滑动窗口向发送节点拉回完整字节后重组，
/// 复用 reply 溢出的同一条 Fetch 拉取路径与同一张暂存表。
async fn reassemble_relay(
    forward: &Arc<LivewireForward>,
    source: NodeId,
    body: LwRelayBody,
) -> Result<LwRelay, ()> {
    match body {
        LwRelayBody::Inline(relay) => Ok(relay),
        LwRelayBody::Stream { stream, chunks } => {
            let reply = LwReply::Stream {
                http_status: 200,
                session: None,
                stream,
                chunks,
                bytes: 0,
            };
            let fetched = forward
                .fetch_stream(source, &reply, &Viewer::anonymous())
                .await;
            match fetched {
                Ok((.., bytes)) => LwRelay::decode(&bytes).map_err(|_| ()),
                Err(_) => Err(()),
            }
        }
    }
}

fn target_label(target: &LwRelayTarget) -> &'static str {
    match target {
        LwRelayTarget::Topic(_) => "topic",
        LwRelayTarget::All => "all",
    }
}

fn wire_target(target: &RelayTarget) -> LwRelayTarget {
    match target {
        RelayTarget::Topic(topic) => LwRelayTarget::Topic(topic.clone()),
        _ => LwRelayTarget::All,
    }
}
