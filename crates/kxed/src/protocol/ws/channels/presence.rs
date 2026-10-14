//! presence channel：第一段是 `presence` 的 topic（Laravel 的 `presence-` 前缀）经 `kxed::net::channels()` 订阅时，
//! 带身份的连接登记为成员，订阅者收到 `presence_state` 全量与 `presence_joined`、`presence_left` 增量。帧格式见同目录 README。

use crate::connection::ConnectionWire;
use crate::topic::TopicFanout;
use crate::{App, AppCtx, AppErr};
use axum::extract::ws::Utf8Bytes;
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::{ChannelCtx, Ws};
use kxed_fabric::{ConnId, Uid};
use kxed_presence::{
    PresenceChange, PresenceMember, TopicPresence, TopicPresenceListener, MAX_TOPIC_MEMBERS,
};
use std::future::Future;
use std::sync::Arc;

const PRESENCE_PREFIX: &str = "presence.";
/// 全量帧给信封与 `truncated` 留出的字节，成员写到这里为止，其余按截断报告。
const STATE_FRAME_RESERVE: usize = 256;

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
    if let (Some(identity), Some(conn)) = (ws.identity(), ws.conn_id()) {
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

/// 把 Presence 的成员变化投给本机这个 topic 的 WebSocket 成员。每个进程都持有全集群副本，只投本机即可；
/// 发送队列满的连接错过这一帧，客户端在重新订阅时由 `presence_state` 纠正。
pub(crate) struct PresenceFrames {
    topics: TopicFanout,
}

impl PresenceFrames {
    pub(crate) fn new(topics: TopicFanout) -> Self {
        Self { topics }
    }
}

impl TopicPresenceListener for PresenceFrames {
    fn presence_changed(&self, topic: &str, change: &PresenceChange) {
        let Some(text) = change_text(topic, change) else {
            return;
        };
        let snapshot = self.topics.snapshot(topic);
        for sink in snapshot.connections().values() {
            if matches!(sink.wire, ConnectionWire::WebSocket) {
                let _ = sink.sender.try_send_local_websocket_text(text.clone());
            }
        }
    }
}

pub(crate) fn state_text(topic: &str, presence: &TopicPresence) -> Utf8Bytes {
    let budget = crate::protocol::MAX_WEBSOCKET_PAYLOAD
        .saturating_sub(STATE_FRAME_RESERVE)
        .saturating_sub(topic.len().saturating_mul(6));
    let mut members = String::new();
    let mut truncated = presence.truncated;
    for member in &presence.members {
        let entry = member_json(member);
        if members.len() + entry.len() + 1 > budget {
            truncated = true;
            break;
        }
        if !members.is_empty() {
            members.push(',');
        }
        members.push_str(&entry);
    }
    let topic = json_string(topic);
    Utf8Bytes::from(format!(
        r#"{{"type":"presence_state","topic":{topic},"members":[{members}],"truncated":{truncated}}}"#
    ))
}

pub(crate) fn change_text(topic: &str, change: &PresenceChange) -> Option<Utf8Bytes> {
    let (kind, member) = match change {
        PresenceChange::Joined(member) => ("presence_joined", member),
        PresenceChange::Left(member) => ("presence_left", member),
        _ => return None,
    };
    let (topic, member) = (json_string(topic), member_json(member));
    Some(Utf8Bytes::from(format!(
        r#"{{"type":"{kind}","topic":{topic},"member":{member}}}"#
    )))
}

/// `info` 是 Presence 校验过的 JSON 文本，原样嵌入；uid 按 UTF-8 写成 `id` 字符串。
fn member_json(member: &PresenceMember) -> String {
    let id = json_string(&String::from_utf8_lossy(&member.uid.0));
    let info = String::from_utf8_lossy(&member.meta);
    format!(r#"{{"id":{id},"info":{info}}}"#)
}

fn json_string(text: &str) -> String {
    serde_json::to_string(text).expect("a string always encodes as JSON")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: &str, info: &str) -> PresenceMember {
        PresenceMember::new(Uid::from(id), Bytes::copy_from_slice(info.as_bytes()))
    }

    #[test]
    fn frames_embed_the_member_info_as_json() {
        let joined = PresenceChange::Joined(member("alice", r#"{"name":"Alice"}"#));
        assert_eq!(
            change_text("presence.room", &joined).unwrap().as_str(),
            r#"{"type":"presence_joined","topic":"presence.room","member":{"id":"alice","info":{"name":"Alice"}}}"#
        );
        let left = PresenceChange::Left(member("bob", "null"));
        assert_eq!(
            change_text("presence.room", &left).unwrap().as_str(),
            r#"{"type":"presence_left","topic":"presence.room","member":{"id":"bob","info":null}}"#
        );
        let state = TopicPresence {
            members: vec![member("alice", "1"), member("bob", "2")],
            truncated: false,
        };
        let text = state_text("presence.room", &state);
        let value: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
        assert_eq!(value["type"], "presence_state");
        assert_eq!(value["members"][1]["id"], "bob");
        assert_eq!(value["members"][1]["info"], 2);
        assert_eq!(value["truncated"], false);
    }

    #[test]
    fn a_state_larger_than_one_frame_is_cut_and_marked_truncated() {
        let info = format!("\"{}\"", "x".repeat(500));
        let members = (0..1024)
            .map(|index| member(&format!("user-{index}"), &info))
            .collect();
        let state = TopicPresence {
            members,
            truncated: false,
        };
        let text = state_text("presence.room", &state);
        assert!(text.len() <= crate::protocol::MAX_WEBSOCKET_PAYLOAD);
        let value: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
        assert_eq!(value["truncated"], true);
        assert!(!value["members"].as_array().unwrap().is_empty());
    }

    #[test]
    fn only_topics_whose_first_segment_is_presence_are_presence_channels() {
        assert!(is_presence_topic("presence.room.1"));
        assert!(!is_presence_topic("presence"));
        assert!(!is_presence_topic("rooms.presence.1"));
    }
}
