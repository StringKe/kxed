//! 入站 Relay 的受管泵：帧从 tell 入口进有界队列，泵在 TaskGroup 里以
//! max_inflight 为并发上限消费，进程 shutdown 能把它一并收走。

use super::{seq_key, target_label, RELAY_INGRESS};
use crate::plugin::{PluginResult, PluginStart};
use crate::plugins::livewire::forward::{
    assets_from_descriptors, effect_from_value, LivewireForward, LwRelay, LwRelayBody,
    LwRelayTarget, LwReply,
};
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use kxed_fabric::NodeId;
use kxed_livewire::{Effect, Html, Viewer};
use std::sync::Arc;

pub(crate) fn spawn_relay_ingress(
    ctx: &PluginStart,
    forward: Arc<LivewireForward>,
) -> PluginResult {
    let Some(mut receiver) = forward.take_relay_rx() else {
        return Ok(());
    };
    let limit = forward.max_inflight();
    let stop = ctx.stop_token();
    ctx.spawn("livewire-relay-ingress", async move {
        let mut running = FuturesUnordered::new();
        loop {
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                Some(()) = running.next(), if !running.is_empty() => {}
                received = receiver.recv(), if running.len() < limit => {
                    let Some((source, body)) = received else {
                        return Ok(());
                    };
                    running.push(deliver_relayed(forward.clone(), source, body));
                }
            }
        }
    })
}

async fn deliver_relayed(forward: Arc<LivewireForward>, source: NodeId, body: LwRelayBody) {
    let metrics = forward.metrics();
    if let LwRelayBody::Retire { page } = &body {
        // 别处已经为同一个逻辑会话重挂成功：本机还留着的同名 page 是 Gone
        // 误判留下的分叉副本，drop_page 幂等，不存在时无事发生。
        let runtime = forward.runtime();
        let _ = runtime.drop_page(page).await;
        metrics.record_relay("all", "delivered");
        return;
    }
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
    let assets = assets_from_descriptors(&runtime, &relay.delivery.assets, &metrics);
    // 序号缺口证明中间有整帧被丢弃：先补一条 lagged 事件，浏览器据此按既有的
    // livewire:realtime-lagged 路径重取状态，而不是静默看到一份跳跃的 DOM。
    if forward
        .sequencer()
        .gap(source, &seq_key(&relay.target), relay.seq)
    {
        notify_lagged(&runtime, &relay.target).await;
    }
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

async fn notify_lagged(runtime: &kxed_livewire::LivewireRuntime, target: &LwRelayTarget) {
    let effect = Effect::Event {
        name: "livewire:realtime-lagged".to_string(),
        payload: serde_json::json!({}),
    };
    let delivered = RELAY_INGRESS.scope((), async move {
        match target {
            LwRelayTarget::Topic(topic) => runtime.push(topic, effect).await.map(|_| ()),
            LwRelayTarget::All => runtime.broadcast(effect).map(|_| ()),
        }
    });
    let _ = delivered.await;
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
        // 调用方已在前面截走 Retire，它不是扇出载荷。
        LwRelayBody::Retire { .. } => Err(()),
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
