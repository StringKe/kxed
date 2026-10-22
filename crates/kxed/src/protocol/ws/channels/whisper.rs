//! whisper（Laravel Echo 的客户端事件）：浏览器把一条事件经服务端转给同 topic 的其他连接，服务端不解读内容。
//! 转发走 `broadcast(..).except(发送者)`，N>1 时与普通广播一样经 Fabric 送到其他进程上的成员。

use super::frames::Reply;
use crate::presence::AppCtxPush;
use crate::AppErr;
use kxed_core::Ws;
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::time::Duration;
use tokio::time::Instant;

/// 每条连接每秒至多转发的 whisper 数，超出的帧回 429 `rate_limited`，连接不断开。
pub(super) const WHISPERS_PER_SECOND: usize = 10;
const WINDOW: Duration = Duration::from_secs(1);

/// 接收方看到的信封是 `{"kind":"kxed.whisper","body":{"event","data"},"topic"}`。
#[crate::event(name = "kxed.whisper")]
struct Whisper {
    event: String,
    data: Value,
}

/// 最近一秒内已转发的 whisper 时刻，滑动窗口计数。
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

/// 只转发本连接经 channels 订阅成功的 topic；成功时没有应答。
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
    if !rate.admit(Instant::now()) {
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
}
