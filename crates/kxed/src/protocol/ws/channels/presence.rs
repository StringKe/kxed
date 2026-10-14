//! presence channel：第一段是 `presence` 的 topic（Laravel 的 `presence-` 前缀）经 `kxed::net::channels()` 订阅时，
//! 带身份的连接登记为成员，订阅者收到 `presence_state` 全量与 `presence_diff` 增量。帧格式见同目录 README。

use crate::connection::ConnectionWire;
use crate::topic::TopicFanout;
use crate::{App, AppCtx, AppErr};
use axum::extract::ws::Utf8Bytes;
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::{ChannelCtx, Ws};
use kxed_fabric::{ConnId, Uid};
use kxed_presence::{
    FrameSendError, FrameSink, PresenceDiff, PresenceMember, TopicPresence, TopicPresenceListener,
    MAX_TOPIC_MEMBERS,
};
use std::future::Future;
use std::sync::Arc;

const PRESENCE_PREFIX: &str = "presence.";
/// 帧给信封、`truncated` 与空数组留出的字节，成员写到这里为止。
const FRAME_RESERVE: usize = 256;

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

/// 把 Presence 的成员变化投给本机这个 topic 的 WebSocket 成员。每个进程都持有全集群副本，只投本机即可。
/// 发送队列满的连接错过的增量无法补发，直接关闭它：客户端重连后重新订阅，由 `presence_state` 纠正成员表。
pub(crate) struct PresenceFrames {
    topics: TopicFanout,
}

impl PresenceFrames {
    pub(crate) fn new(topics: TopicFanout) -> Self {
        Self { topics }
    }
}

impl TopicPresenceListener for PresenceFrames {
    fn presence_changed(&self, diff: &PresenceDiff) {
        let snapshot = self.topics.snapshot(&diff.topic);
        if !snapshot.has_websocket() {
            return;
        }
        let texts = diff_texts(diff);
        for sink in snapshot.connections().values() {
            if !matches!(sink.wire, ConnectionWire::WebSocket) {
                continue;
            }
            for text in &texts {
                let sent = sink.sender.try_send_local_websocket_text(text.clone());
                if sent == Err(FrameSendError::Full) {
                    FrameSink::close(&sink.sender);
                    break;
                }
            }
        }
    }
}

fn frame_budget(topic: &str) -> usize {
    crate::protocol::MAX_WEBSOCKET_PAYLOAD
        .saturating_sub(FRAME_RESERVE)
        .saturating_sub(topic.len().saturating_mul(6))
}

pub(crate) fn state_text(topic: &str, presence: &TopicPresence) -> Utf8Bytes {
    let budget = frame_budget(topic);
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

/// 通常是一帧。装不下时切成多帧，`leaves` 全部排在 `joins` 之前，客户端逐帧先删后加的结果与一帧相同。
pub(crate) fn diff_texts(diff: &PresenceDiff) -> Vec<Utf8Bytes> {
    let budget = frame_budget(&diff.topic);
    let topic = json_string(&diff.topic);
    let entries = (diff.leaves.iter().map(|member| (false, member)))
        .chain(diff.joins.iter().map(|member| (true, member)));
    let mut texts = Vec::new();
    let (mut joins, mut leaves) = (String::new(), String::new());
    for (joined, member) in entries {
        let entry = member_json(member);
        let used = joins.len() + leaves.len();
        if used > 0 && used + entry.len() + 2 > budget {
            texts.push(diff_text(&topic, &joins, &leaves));
            (joins, leaves) = (String::new(), String::new());
        }
        let side = if joined { &mut joins } else { &mut leaves };
        if !side.is_empty() {
            side.push(',');
        }
        side.push_str(&entry);
    }
    if !joins.is_empty() || !leaves.is_empty() {
        texts.push(diff_text(&topic, &joins, &leaves));
    }
    texts
}

fn diff_text(topic: &str, joins: &str, leaves: &str) -> Utf8Bytes {
    Utf8Bytes::from(format!(
        r#"{{"type":"presence_diff","topic":{topic},"joins":[{joins}],"leaves":[{leaves}]}}"#
    ))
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
        let diff = PresenceDiff::new(
            "presence.room",
            vec![member("alice", r#"{"name":"Alice"}"#)],
            vec![member("bob", "null")],
        );
        let texts: Vec<String> = diff_texts(&diff)
            .iter()
            .map(|text| text.as_str().to_owned())
            .collect();
        assert_eq!(
            texts,
            [
                r#"{"type":"presence_diff","topic":"presence.room","joins":[{"id":"alice","info":{"name":"Alice"}}],"leaves":[{"id":"bob","info":null}]}"#
            ]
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
    fn a_diff_larger_than_one_frame_sends_every_leave_before_any_join() {
        let info = format!("\"{}\"", "x".repeat(500));
        let crowd = |prefix: &str| -> Vec<PresenceMember> {
            (0..200)
                .map(|index| member(&format!("{prefix}-{index}"), &info))
                .collect()
        };
        let diff = PresenceDiff::new("presence.room", crowd("in"), crowd("out"));
        let frames: Vec<serde_json::Value> = diff_texts(&diff)
            .iter()
            .inspect(|text| assert!(text.as_str().len() <= crate::protocol::MAX_WEBSOCKET_PAYLOAD))
            .map(|text| serde_json::from_str(text.as_str()).unwrap())
            .collect();
        assert!(frames.len() > 1);
        let ids = |side: &str| -> Vec<String> {
            let members = frames
                .iter()
                .flat_map(|frame| frame[side].as_array().unwrap());
            members
                .map(|member| member["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(ids("leaves").len(), 200);
        assert_eq!(ids("joins").len(), 200);
        let first_join = frames
            .iter()
            .position(|frame| !frame["joins"].as_array().unwrap().is_empty());
        let last_leave = frames
            .iter()
            .rposition(|frame| !frame["leaves"].as_array().unwrap().is_empty());
        assert!(
            last_leave <= first_join,
            "a later frame never removes a member an earlier frame added"
        );
    }

    #[test]
    fn a_subscriber_whose_queue_is_full_is_closed_instead_of_missing_a_diff() {
        use crate::connection::{ConnectionTermination, TopicSink};
        use crate::outbound::ClientFrameSender;
        let topics = TopicFanout::new(16);
        let frames = PresenceFrames::new(topics.clone());
        let termination = ConnectionTermination::new();
        let (sender, _receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        let sink = TopicSink {
            sender: sender.clone(),
            wire: ConnectionWire::WebSocket,
        };
        topics.join("presence.room", 1, sink).unwrap();
        let diff = PresenceDiff::new("presence.room", Vec::new(), vec![member("bob", "null")]);
        frames.presence_changed(&diff);
        assert!(!termination.is_requested(), "a diff that fits is queued");
        while sender
            .try_send_local_websocket_text(Utf8Bytes::from_static("filler"))
            .is_ok()
        {}
        frames.presence_changed(&diff);
        assert!(
            termination.is_requested(),
            "a subscriber that cannot take the diff reconnects and resyncs from presence_state"
        );
    }

    #[test]
    fn only_topics_whose_first_segment_is_presence_are_presence_channels() {
        assert!(is_presence_topic("presence.room.1"));
        assert!(!is_presence_topic("presence"));
        assert!(!is_presence_topic("rooms.presence.1"));
    }
}
