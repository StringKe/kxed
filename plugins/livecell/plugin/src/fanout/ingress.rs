//! 入站 Relay 的受管泵：帧从 tell 入口进有界队列，泵在 TaskGroup 里以
//! max_in_flight 为并发上限消费，进程 shutdown 能把它一并收走。

use super::admit::{admit_relay, admit_source, Refusal};
use super::{seq_key, target_label, RELAY_INGRESS};
use crate::forward::{
    assets_from_descriptors, LcRelay, LcRelayBody, LcRelayTarget, LcReply, LivecellForward,
    SeqVerdict,
};
use crate::mesh::OwnerId;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use kxed_core::plugin::{PluginResult, PluginRun};
use kxed_livecell::{Effect, Html, Viewer};
use std::sync::Arc;

pub(crate) fn spawn_relay_ingress(ctx: &PluginRun, forward: Arc<LivecellForward>) -> PluginResult {
    let Some(mut receiver) = forward.take_relay_rx() else {
        return Ok(());
    };
    let limit = forward.max_in_flight();
    let stop = ctx.stop_token();
    let order = Arc::new(tokio::sync::Mutex::new(()));
    ctx.spawn("livecell-relay-ingress", async move {
        let mut running = FuturesUnordered::new();
        loop {
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                Some(()) = running.next(), if !running.is_empty() => {}
                received = receiver.recv(), if running.len() < limit => {
                    let Some((source, epoch, body)) = received else {
                        return Ok(());
                    };
                    running.push(deliver_relayed(forward.clone(), order.clone(), source, epoch, body));
                }
            }
        }
    })
}

pub(super) async fn deliver_relayed(
    forward: Arc<LivecellForward>,
    order: Arc<tokio::sync::Mutex<()>>,
    source: OwnerId,
    epoch: [u8; 8],
    body: LcRelayBody,
) {
    let metrics = forward.metrics();
    if admit_source(forward.mesh(), source).is_err() {
        let label = match &body {
            LcRelayBody::Retire { .. } => "retire",
            LcRelayBody::Notify(_) => "notify",
            _ => "topic",
        };
        return refuse(
            &forward,
            label,
            source,
            "relay source is not a live cluster peer",
        );
    }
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
    if let LcRelayBody::Publish(message) = body {
        let _ordered = order.lock().await;
        return crate::forward::deliver_publish(&forward, message);
    }
    if let LcRelayBody::Notify(notify) = body {
        let _ordered = order.lock().await;
        return crate::notify::deliver_notify(&forward, notify);
    }
    let mut relay = match reassemble_relay(&forward, source, body).await {
        Ok(relay) => relay,
        Err(()) => {
            metrics.record_relay("topic", "rejected");
            return;
        }
    };
    let label = target_label(&relay.target);
    let runtime = forward.runtime();
    let effect = match admit_relay(forward.mesh(), &runtime, source, &mut relay) {
        Ok(effect) => effect,
        Err(Refusal::Markup(reason)) => return refuse(&forward, label, source, reason),
        Err(Refusal::Source | Refusal::Effect) => {
            return refuse(&forward, label, source, "relayed effect is not admissible");
        }
    };
    let Ok(assets) = assets_from_descriptors(&runtime, &relay.delivery.assets, &metrics) else {
        return refuse(
            &forward,
            label,
            source,
            "relayed asset does not match the local registry",
        );
    };
    // 拉取并发、序号判定与投递串行：大载荷拉取中的旧帧晚于新帧完成时放弃，
    // 不能覆盖新 DOM；缺口证明中间有帧被丢弃，先补 lagged 让浏览器重取状态。
    let _ordered = order.lock().await;
    match forward
        .sequencer()
        .admit(source, epoch, &seq_key(&relay.target), relay.seq)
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
                    // 已经过 admit：可执行标记已被结构检查拒绝，其余惰性 HTML 按集群成员信任原样投递。
                    let html = Html::dangerously_from_raw(html).with_assets(&assets);
                    runtime.realtime(&topic, selector, html).await
                }
                effect => runtime.broadcast(&topic, effect).await,
            },
            LcRelayTarget::All => runtime.broadcast_all(effect),
        }
    });
    match delivery.await {
        Ok(_) => metrics.record_relay(label, "delivered"),
        Err(_) => metrics.record_relay(label, "rejected"),
    }
}

fn refuse(forward: &LivecellForward, label: &'static str, source: OwnerId, reason: &'static str) {
    forward.metrics().record_relay(label, "rejected");
    if let Some(suppressed) = forward.relay_warnings().admit() {
        tracing::warn!(target: "kxed::livecell", %source, suppressed, reason, "livecell relay frame rejected");
    }
}

async fn notify_lagged(runtime: &kxed_livecell::LivecellRuntime, target: &LcRelayTarget) {
    let effect = Effect::Event {
        name: "livecell:realtime-lagged".to_string(),
        payload: serde_json::json!({}),
    };
    let delivered = RELAY_INGRESS.scope((), async move {
        match target {
            LcRelayTarget::Topic(topic) => runtime.broadcast(topic, effect).await.map(|_| ()),
            LcRelayTarget::All => runtime.broadcast_all(effect).map(|_| ()),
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
        // 调用方已在前面截走 Retire、Publish 与 Notify，它们不是 effect 扇出载荷。
        LcRelayBody::Retire { .. } | LcRelayBody::Publish(_) | LcRelayBody::Notify(_) => Err(()),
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
