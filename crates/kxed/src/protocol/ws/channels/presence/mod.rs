//! presence channel：第一段是 `presence` 的 topic（Laravel 的 `presence-` 前缀）经 `kxed::net::channels()` 订阅时，
//! 带身份的连接登记为成员，订阅者收到 `presence_state` 全量与 `presence_diff` 增量。帧格式见 channels 目录的 README。

mod resync;
#[cfg(test)]
mod resync_tests;
#[cfg(test)]
mod tests;
mod text;

use crate::outbound::CONNECTION_OUTBOUND_FAIR_SHARE;
use crate::topic::TopicFanout;
use crate::{App, AppCtx, AppErr};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::{ChannelCtx, Ws};
use kxed_fabric::{ConnId, Uid};
use kxed_presence::{PresenceDiff, PresenceRuntime, TopicPresenceListener, MAX_TOPIC_MEMBERS};
use resync::{Resync, States};
use std::future::Future;
use std::sync::Arc;
use text::{diff_texts, state_text};

const PRESENCE_PREFIX: &str = "presence.";

type Resolver =
    Arc<dyn Fn(ChannelCtx) -> BoxFuture<'static, Result<serde_json::Value, AppErr>> + Send + Sync>;

/// `App::presence_info` 登记的成员信息回调。
pub(crate) struct PresenceInfo(Resolver);

impl App {
    /// presence channel 的成员信息（Laravel 在频道回调里返回的数组）：订阅通过规则后调用，返回值是该连接的成员 `info`。
    /// 没有登记时 `info` 是 `null`；返回 `Err` 时订阅按同一错误拒绝。序列化后至多 `MAX_PRESENCE_META_BYTES` 字节。
    pub fn presence_info<F, Fut>(mut self, info: F) -> Self
    where
        F: Fn(ChannelCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<serde_json::Value, AppErr>> + Send + 'static,
    {
        let resolver: Resolver = Arc::new(
            move |ctx: ChannelCtx| -> BoxFuture<'static, Result<serde_json::Value, AppErr>> {
                Box::pin(info(ctx))
            },
        );
        self.provided.push(Box::new(
            move |plugins: &mut crate::plugin::PluginManager| {
                plugins.provide(PresenceInfo(resolver)).map(drop)
            },
        ));
        self
    }
}

fn is_presence_topic(topic: &str) -> bool {
    topic.starts_with(PRESENCE_PREFIX)
}

/// 按频道规则订阅；presence topic 在登记成员或发送全量失败时退出 topic（连带撤销登记），订阅按同一错误拒绝。
pub(super) async fn subscribe(ws: &Ws, topic: &str) -> Result<(), AppErr> {
    ws.subscribe(topic).await?;
    if !is_presence_topic(topic) {
        return Ok(());
    }
    let joined = subscribed(ws, topic).await;
    if joined.is_err() {
        let _ = ws.leave(topic);
    }
    joined
}

/// 带身份的连接按 subject 登记为成员，再把当前全量发给这条连接；匿名连接只旁观，不登记。
async fn subscribed(ws: &Ws, topic: &str) -> Result<(), AppErr> {
    let ctx: &AppCtx = ws.as_ref();
    let runtime = crate::context::operational_runtime(ctx)?;
    if let (Some(identity), Some(conn)) = (ws.identity(), ws.connection_id()) {
        let info = match ctx.state::<PresenceInfo>() {
            Some(resolver) => (resolver.0)(ChannelCtx::new(ctx.clone(), topic)).await?,
            None => serde_json::Value::Null,
        };
        let meta =
            serde_json::to_vec(&info).map_err(|_| AppErr::from(kxed_fabric::Reject::Encode))?;
        let uid = Uid::from(identity.subject());
        runtime
            .presence
            .track(topic, ConnId(conn.get()), uid, Bytes::from(meta))?;
    }
    let state = runtime.presence.topic_presence(topic, MAX_TOPIC_MEMBERS)?;
    ws.send_text_wait(state_text(topic, &state)).await?;
    Ok(())
}

/// 把 Presence 的成员变化投给本机这个 topic 的 WebSocket 成员。每个进程都持有全集群副本，只投本机即可。
/// 错过的增量无法补发：收不下 diff 的连接、超过公平份额的大 diff 与积压超限的 topic 都改发一帧 `presence_state`。
pub(crate) struct PresenceFrames {
    topics: TopicFanout,
    resync: Resync,
}

impl PresenceFrames {
    pub(crate) fn new(topics: TopicFanout, presence: &Arc<PresenceRuntime>) -> Self {
        let presence = Arc::downgrade(presence);
        let states: States = Arc::new(move |topic: &str| {
            presence
                .upgrade()
                .and_then(|presence| presence.topic_presence(topic, MAX_TOPIC_MEMBERS).ok())
                .unwrap_or_default()
        });
        Self::with_states(topics, states)
    }

    fn with_states(topics: TopicFanout, states: States) -> Self {
        Self {
            topics,
            resync: Resync::new(states),
        }
    }
}

impl TopicPresenceListener for PresenceFrames {
    fn presence_changed(&self, diff: &PresenceDiff) {
        let snapshot = self.topics.snapshot(&diff.topic);
        if !snapshot.has_websocket() {
            return;
        }
        let texts = diff_texts(diff);
        let bytes: usize = texts.iter().map(|text| text.len()).sum();
        let texts = (bytes <= CONNECTION_OUTBOUND_FAIR_SHARE).then_some(texts.as_slice());
        self.resync.fan_out(&diff.topic, &snapshot, texts);
    }

    fn presence_resync(&self, topic: &str) {
        let snapshot = self.topics.snapshot(topic);
        if snapshot.has_websocket() {
            self.resync.fan_out(&Arc::from(topic), &snapshot, None);
        }
    }
}
