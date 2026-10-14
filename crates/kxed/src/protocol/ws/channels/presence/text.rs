//! `presence_state` 与 `presence_diff` 的帧文本，每帧不超过一个 WebSocket 帧上限。

use axum::extract::ws::Utf8Bytes;
use kxed_presence::{PresenceDiff, PresenceMember, TopicPresence};

/// 帧给信封、`truncated` 与空数组留出的字节，成员写到这里为止。
const FRAME_RESERVE: usize = 256;

fn frame_budget(topic: &str) -> usize {
    crate::protocol::MAX_WEBSOCKET_PAYLOAD
        .saturating_sub(FRAME_RESERVE)
        .saturating_sub(topic.len().saturating_mul(6))
}

pub(super) fn state_text(topic: &str, presence: &TopicPresence) -> Utf8Bytes {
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
pub(super) fn diff_texts(diff: &PresenceDiff) -> Vec<Utf8Bytes> {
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
