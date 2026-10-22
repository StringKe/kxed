//! whisper（Laravel Echo 的客户端事件）：浏览器把一条事件经服务端转给同 topic 的其他连接，服务端不解读内容。
//! 转发走 `broadcast(..).except(发送者)`，N>1 时与普通广播一样经 Fabric 送到其他进程上的成员。
//! 一条 whisper 会被放大成订阅者数份，所以缺省关闭、`data` 有小上限，并按连接与按 topic 各限一道速率。

use super::frames::Reply;
use crate::presence::AppCtxPush;
use crate::topic::ChannelRules;
use crate::{AppCtx, AppErr};
use kxed_core::Ws;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;
use tokio::time::Instant;

/// 每条连接每秒至多转发的 whisper 数，超出的帧回 429 `rate_limited`，连接不断开。
pub(super) const WHISPERS_PER_SECOND: usize = 10;
/// 每个 topic 在本进程每秒至多转发的 whisper 数，挡住多条连接合起来放大。
pub(super) const WHISPERS_PER_TOPIC_PER_SECOND: usize = 50;
/// `data` 序列化后的上限：whisper 只带「正在输入」这类小信号，超出回 413。
pub(super) const MAX_WHISPER_DATA_BYTES: usize = 4 * 1024;
/// 按 topic 计数的表达到这个条数时先清掉过了窗口的 topic，仍满则拒绝，表不会无界增长。
const TRACKED_TOPICS: usize = 65_536;
const WINDOW: Duration = Duration::from_secs(1);

/// 接收方看到的信封是 `{"kind":"kxed.whisper","body":{"event","data"},"topic"}`。
#[crate::event(name = "kxed.whisper")]
struct Whisper {
    event: String,
    data: Value,
}

/// 最近一秒内本连接已转发的 whisper 时刻，滑动窗口计数。
#[derive(Default)]
pub(super) struct WhisperRate(VecDeque<Instant>);

impl WhisperRate {
    fn admit(&mut self, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|sent| now.duration_since(*sent) >= WINDOW)
        {
            self.0.pop_front();
        }
        if self.0.len() >= WHISPERS_PER_SECOND {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

/// 本进程按 topic 的 1 秒固定窗口计数，`App::allow_whisper` 放进 `AppState`。
#[derive(Default)]
pub(crate) struct WhisperTopicRate(Mutex<HashMap<String, (Instant, usize)>>);

impl WhisperTopicRate {
    fn admit(&self, topic: &str, now: Instant) -> bool {
        let mut windows = self.0.lock();
        if windows.len() >= TRACKED_TOPICS && !windows.contains_key(topic) {
            windows.retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
            if windows.len() >= TRACKED_TOPICS {
                return false;
            }
        }
        let (start, count) = windows.entry(topic.to_owned()).or_insert((now, 0));
        if now.duration_since(*start) >= WINDOW {
            *start = now;
            *count = 0;
        }
        if *count >= WHISPERS_PER_TOPIC_PER_SECOND {
            return false;
        }
        *count += 1;
        true
    }
}

/// 只转发本连接经 channels 订阅成功、且 `App::allow_whisper` 放行的 topic；成功时没有应答。
pub(super) async fn forward(
    ws: &Ws,
    topics: &HashSet<String>,
    rate: &mut WhisperRate,
    topic: String,
    event: String,
    data: Value,
) -> Option<Reply> {
    if !topics.contains(&topic) {
        return Some(denied(topic, event, 403, "channel_not_subscribed"));
    }
    let ctx: &AppCtx = ws.as_ref();
    let rules = ctx.state::<ChannelRules>();
    let topic_rate = ctx.state::<WhisperTopicRate>();
    let (Some(rules), Some(topic_rate)) = (rules, topic_rate) else {
        return Some(denied(topic, event, 403, "topic_whisper_denied"));
    };
    if !rules.whisper_allowed(&topic) {
        return Some(denied(topic, event, 403, "topic_whisper_denied"));
    }
    if !serde_json::to_vec(&data).is_ok_and(|bytes| bytes.len() <= MAX_WHISPER_DATA_BYTES) {
        return Some(denied(topic, event, 413, "topic_whisper_too_large"));
    }
    let now = Instant::now();
    if !rate.admit(now) || !topic_rate.admit(&topic, now) {
        return Some(denied(topic, event, 429, "rate_limited"));
    }
    let whisper = Whisper {
        event: event.clone(),
        data,
    };
    match ws
        .broadcast(&topic, whisper)
        .except(ws.connection_id())
        .await
    {
        Ok(()) => None,
        Err(error) => {
            let error = AppErr::from(error);
            let status = error.status().as_u16();
            let code = error.code().unwrap_or("channel_unavailable").to_owned();
            Some(Reply::Denied {
                topic,
                status,
                error: code,
                event: Some(event),
            })
        }
    }
}

fn denied(topic: String, event: String, status: u16, error: &str) -> Reply {
    Reply::Denied {
        topic,
        status,
        error: error.to_owned(),
        event: Some(event),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_admits_ten_per_sliding_second() {
        let mut rate = WhisperRate::default();
        let start = Instant::now();
        for _ in 0..WHISPERS_PER_SECOND {
            assert!(rate.admit(start));
        }
        assert!(!rate.admit(start + Duration::from_millis(999)));
        for _ in 0..WHISPERS_PER_SECOND {
            assert!(rate.admit(start + WINDOW));
        }
        assert!(!rate.admit(start + WINDOW));
    }

    #[test]
    fn the_topic_rate_caps_all_connections_together() {
        let rate = WhisperTopicRate::default();
        let start = Instant::now();
        for _ in 0..WHISPERS_PER_TOPIC_PER_SECOND {
            assert!(rate.admit("room", start));
        }
        assert!(!rate.admit("room", start + Duration::from_millis(999)));
        assert!(rate.admit("other", start), "each topic has its own window");
        assert!(rate.admit("room", start + WINDOW));
    }

    #[test]
    fn a_full_topic_table_drops_expired_windows_before_refusing() {
        let rate = WhisperTopicRate::default();
        let start = Instant::now();
        for n in 0..TRACKED_TOPICS {
            assert!(rate.admit(&n.to_string(), start));
        }
        assert!(
            !rate.admit("fresh", start),
            "a full table refuses new topics"
        );
        assert!(
            rate.admit("fresh", start + WINDOW),
            "expired windows make room"
        );
    }
}
