//! 入站 Relay 的受管泵：帧从 tell 入口进有界队列，泵在 TaskGroup 里以
//! max_inflight 为并发上限消费，进程 shutdown 能把它一并收走。

use super::{seq_key, target_label, RELAY_INGRESS};
use crate::forward::{
    assets_from_descriptors, effect_from_value, LcRelay, LcRelayBody, LcRelayTarget, LcReply,
    LivecellForward, SeqVerdict,
};
use crate::mesh::OwnerId;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use kxed_core::plugin::{PluginResult, PluginStart};
use kxed_livecell::{Effect, Html, Viewer};
use std::sync::Arc;

pub(crate) fn spawn_relay_ingress(
    ctx: &PluginStart,
    forward: Arc<LivecellForward>,
) -> PluginResult {
    let Some(mut receiver) = forward.take_relay_rx() else {
        return Ok(());
    };
    let limit = forward.max_inflight();
    let stop = ctx.stop_token();
    let order = Arc::new(tokio::sync::Mutex::new(()));
    ctx.spawn("livecell-relay-ingress", async move {
        let mut running = FuturesUnordered::new();
        loop {
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                Some(()) = running.next(), if !running.is_empty() => {}
                received = receiver.recv(), if running.len() < limit => {
                    let Some((source, body)) = received else {
                        return Ok(());
                    };
                    running.push(deliver_relayed(forward.clone(), order.clone(), source, body));
                }
            }
        }
    })
}

async fn deliver_relayed(
    forward: Arc<LivecellForward>,
    order: Arc<tokio::sync::Mutex<()>>,
    source: OwnerId,
    body: LcRelayBody,
) {
    let metrics = forward.metrics();
    if let LcRelayBody::Retire { page, session } = &body {
        // touch_connection 只在 page 登记于该 session 时成功：token 可被旁人看到，
        // session cookie 不能，伪造的作废因此摘不掉别人的页面。
        // 只有一个节点持有该 page，其余节点未命中是常态，记 skipped。
        let runtime = forward.runtime();
        if runtime.touch_connection(session, page).is_err() {
            metrics.record_relay("retire", "skipped");
            return;
        }
        let _ = runtime.drop_page(page).await;
        metrics.record_relay("retire", "delivered");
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
    // 拉取并发、序号判定与投递串行：大载荷拉取中的旧帧晚于新帧完成时放弃，
    // 不能覆盖新 DOM；缺口证明中间有帧被丢弃，先补 lagged 让浏览器重取状态。
    let _ordered = order.lock().await;
    let window = forward.max_inflight() as u64;
    match forward
        .sequencer()
        .admit(source, &seq_key(&relay.target), relay.seq, window)
    {
        SeqVerdict::Stale => {
            metrics.record_relay(label, "skipped");
            notify_lagged(&runtime, &relay.target).await;
            return;
        }
        SeqVerdict::Gap => notify_lagged(&runtime, &relay.target).await,
        SeqVerdict::Next => {}
    }
    let delivery = RELAY_INGRESS.scope((), async move {
        match relay.target {
            LcRelayTarget::Topic(topic) => match effect {
                Effect::Morph {
                    target: selector,
                    html,
                } => {
                    let html = Html::trusted(html).with_assets(&assets);
                    runtime.realtime(&topic, selector, html).await
                }
                effect => runtime.push(&topic, effect).await,
            },
            LcRelayTarget::All => runtime.broadcast(effect),
        }
    });
    match delivery.await {
        Ok(_) => metrics.record_relay(label, "delivered"),
        Err(_) => metrics.record_relay(label, "rejected"),
    }
}

async fn notify_lagged(runtime: &kxed_livecell::LivecellRuntime, target: &LcRelayTarget) {
    let effect = Effect::Event {
        name: "livecell:realtime-lagged".to_string(),
        payload: serde_json::json!({}),
    };
    let delivered = RELAY_INGRESS.scope((), async move {
        match target {
            LcRelayTarget::Topic(topic) => runtime.push(topic, effect).await.map(|_| ()),
            LcRelayTarget::All => runtime.broadcast(effect).map(|_| ()),
        }
    });
    let _ = delivered.await;
}

/// Inline 直接解码；Stream 按滑动窗口向发送节点拉回完整字节后重组，
/// 复用 reply 溢出的同一条 Fetch 拉取路径与同一张暂存表。
async fn reassemble_relay(
    forward: &Arc<LivecellForward>,
    source: OwnerId,
    body: LcRelayBody,
) -> Result<LcRelay, ()> {
    match body {
        LcRelayBody::Inline(relay) => Ok(relay),
        // 调用方已在前面截走 Retire，它不是扇出载荷。
        LcRelayBody::Retire { .. } => Err(()),
        LcRelayBody::Stream { stream, chunks } => {
            let reply = LcReply::Stream {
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
                Ok((.., bytes)) => LcRelay::decode(&bytes).map_err(|_| ()),
                Err(_) => Err(()),
            }
        }
    }
}
