//! `Socket::relay::<E>(pattern)`：浏览器的 `E` 事件在匹配 `pattern` 的 topic 上经服务端校验后转给同 topic 的其他连接（client event），发送者不收到。
//! 一条会被放大成订阅者数份，所以只放行登记过的 topic 模式，body 有小上限，并按连接与按 topic 各限一道速率；N>1 时转发与普通广播一样经 Fabric 送到其他进程。

use super::dispatch::Route;
use super::extract::{EventCx, FromConn as _, Msg, Topic};
use crate::AppErr;
use crate::ctx::AppCtxPush as _;
use crate::topic::{path_of, route_of};
use futures_util::future::BoxFuture;
use kxed_core::http::StatusCode;
use kxed_runtime::event::Event;
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 每条连接每秒至多转发的帧数，超出的帧回 429 `rate_limited`，连接不断开。
pub(super) const RELAYS_PER_SECOND: usize = 10;
/// 每个 topic 在本进程每秒至多转发的帧数，挡住多条连接合起来放大。
pub(super) const RELAYS_PER_TOPIC_PER_SECOND: usize = 50;
/// 事件体序列化后的上限：relay 只带「正在输入」这类小信号，超出回 413 `body_too_large`。
pub(super) const MAX_RELAY_BODY_BYTES: usize = 4 * 1024;
/// 按 topic 计数的表达到这个条数时先清掉过了窗口的 topic，仍满则拒绝，表不会无界增长。
const TRACKED_TOPICS: usize = 65_536;
const WINDOW: Duration = Duration::from_secs(1);

/// 最近一秒内本连接已转发的时刻，滑动窗口计数。
#[derive(Default)]
pub(super) struct ConnRate(VecDeque<Instant>);

impl ConnRate {
    /// 每次尝试都扣一份额度，不论后面的校验是否通过：失败的帧同样要解析与回复，不能无限发。
    fn admit(&mut self, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|sent| now.duration_since(*sent) >= WINDOW)
        {
            self.0.pop_front();
        }
        let room = self.0.len() < RELAYS_PER_SECOND;
        if room {
            self.0.push_back(now);
        }
        room
    }
}

/// 按 topic 的 1 秒固定窗口计数，由一个 `Socket` 的全部连接共用。
#[derive(Default)]
pub(super) struct TopicRate(Mutex<Windows>);

#[derive(Default)]
struct Windows {
    counts: HashMap<String, (Instant, usize)>,
    swept: Option<Instant>,
}

impl TopicRate {
    fn admit(&self, topic: &str, now: Instant) -> bool {
        let mut windows = self.0.lock();
        if let Some((start, count)) = windows.counts.get_mut(topic) {
            if now.duration_since(*start) >= WINDOW {
                *start = now;
                *count = 0;
            }
            if *count >= RELAYS_PER_TOPIC_PER_SECOND {
                return false;
            }
            *count += 1;
            return true;
        }
        // 表满时每个窗口至多清理一次：一秒内灌满新 topic 的连接不能让每次尝试都扫全表。
        if windows.counts.len() >= TRACKED_TOPICS {
            let due = windows
                .swept
                .is_none_or(|swept| now.duration_since(swept) >= WINDOW);
            if due {
                windows
                    .counts
                    .retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
                windows.swept = Some(now);
            }
            if windows.counts.len() >= TRACKED_TOPICS {
                return false;
            }
        }
        windows.counts.insert(topic.to_owned(), (now, 1));
        true
    }
}

/// 一个事件允许转发的 topic 模式，写法同 `App::channel`。
#[derive(Default)]
pub(super) struct Allowed(matchit::Router<()>);

impl Allowed {
    pub(super) fn insert(&mut self, pattern: &str) -> Result<(), String> {
        let path = route_of(pattern).map_err(|error| format!("Socket::relay: {error}"))?;
        self.0.insert(path, ()).map_err(|error| {
            format!("Socket::relay: pattern {pattern:?} cannot be registered: {error}")
        })
    }

    fn permits(&self, topic: &str) -> bool {
        path_of(topic).is_some_and(|path| self.0.at(&path).is_ok())
    }
}

pub(super) fn route<E>(allowed: Arc<Mutex<Allowed>>, topics: Arc<TopicRate>) -> Route
where
    E: Event + DeserializeOwned,
{
    Arc::new(
        move |cx: Arc<EventCx>| -> BoxFuture<'static, Result<Option<Value>, AppErr>> {
            let allowed = allowed.clone();
            let topics = topics.clone();
            Box::pin(async move {
                relay::<E>(&cx, &allowed, &topics).await?;
                Ok(None)
            })
        },
    )
}

fn refuse(status: StatusCode, message: &'static str, code: &'static str) -> AppErr {
    AppErr::new(status, message).with_code(code)
}

async fn relay<E>(cx: &EventCx, allowed: &Mutex<Allowed>, topics: &TopicRate) -> Result<(), AppErr>
where
    E: Event + DeserializeOwned,
{
    let now = Instant::now();
    if !cx.conn().rate().lock().admit(now) {
        return Err(refuse(
            StatusCode::TOO_MANY_REQUESTS,
            "too many relayed events",
            "rate_limited",
        ));
    }
    let topic = Topic::from_conn(cx).await?;
    if !allowed.lock().permits(&topic) {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "this event is not relayed on the topic",
            "relay_not_allowed",
        ));
    }
    if cx.body().to_string().len() > MAX_RELAY_BODY_BYTES {
        return Err(refuse(
            StatusCode::PAYLOAD_TOO_LARGE,
            "the relayed event body is too large",
            "body_too_large",
        ));
    }
    let Msg(event) = Msg::<E>::from_conn(cx).await?;
    if !topics.admit(&topic, now) {
        return Err(refuse(
            StatusCode::TOO_MANY_REQUESTS,
            "too many relayed events",
            "rate_limited",
        ));
    }
    // 没有任何其他成员接纳不是发送者的错，回执照给。
    if let Err(error) = cx.broadcast(&topic, event).except(cx.conn().id()).await {
        tracing::debug!(%error, topic = &*topic, "relayed event had no taker");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_admits_ten_per_sliding_second_and_failures_count_too() {
        let mut rate = ConnRate::default();
        let start = Instant::now();
        for _ in 0..RELAYS_PER_SECOND {
            assert!(rate.admit(start));
        }
        assert!(!rate.admit(start + Duration::from_millis(999)));
        for _ in 0..RELAYS_PER_SECOND {
            assert!(rate.admit(start + WINDOW));
        }
        assert!(!rate.admit(start + WINDOW));
    }

    #[test]
    fn the_topic_rate_caps_all_connections_together() {
        let rate = TopicRate::default();
        let start = Instant::now();
        for _ in 0..RELAYS_PER_TOPIC_PER_SECOND {
            assert!(rate.admit("room", start));
        }
        assert!(!rate.admit("room", start + Duration::from_millis(999)));
        assert!(rate.admit("other", start), "each topic has its own window");
        assert!(rate.admit("room", start + WINDOW));
    }

    #[test]
    fn a_full_topic_table_drops_expired_windows_before_refusing() {
        let rate = TopicRate::default();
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

    #[test]
    fn patterns_decide_which_topics_may_relay() {
        let mut allowed = Allowed::default();
        allowed.insert("room.{id}").unwrap();
        allowed.insert("dm.{a}.{b}").unwrap();
        assert!(allowed.permits("room.7"));
        assert!(allowed.permits("dm.1.2"));
        assert!(!allowed.permits("room"));
        assert!(!allowed.permits("news"));
        assert!(!allowed.permits("room.7.extra"));
        assert!(allowed.insert("room.{other}").is_err());
    }
}
