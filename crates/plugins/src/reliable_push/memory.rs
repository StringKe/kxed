//! 内存后端：序号与保留日志都在本进程，只适合单进程与测试；进程重启后序号从 1 重新开始。

use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{ReliablePush, Replay, TopicEvent};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};

/// 内存后端缓存的最大 topic 数，超出时淘汰最久未写入的 topic，防随机 topic 名打爆内存。
pub(crate) const MAX_TOPICS: usize = 10_000;

struct Log {
    next: u64,
    touched: u64,
    events: VecDeque<TopicEvent>,
}

#[derive(Default)]
struct State {
    clock: u64,
    logs: HashMap<String, Log>,
    order: BTreeMap<u64, String>,
}

pub(crate) struct MemoryPush {
    retention: usize,
    max_topics: usize,
    state: Mutex<State>,
}

impl MemoryPush {
    pub(crate) fn new(retention: usize) -> Self {
        Self::with_limits(retention, MAX_TOPICS)
    }

    pub(crate) fn with_limits(retention: usize, max_topics: usize) -> Self {
        Self {
            retention: retention.max(1),
            max_topics: max_topics.max(1),
            state: Mutex::new(State::default()),
        }
    }

    fn record(&self, topic: String, name: String, payload: Value) -> u64 {
        let mut state = self.state.lock();
        if !state.logs.contains_key(&topic) {
            while state.logs.len() >= self.max_topics {
                let Some((_, oldest)) = state.order.pop_first() else {
                    break;
                };
                state.logs.remove(&oldest);
            }
        }
        state.clock = state.clock.saturating_add(1);
        let touched = state.clock;
        if let Some(prev_touched) = state.logs.get(&topic).map(|log| log.touched) {
            state.order.remove(&prev_touched);
        }
        state.order.insert(touched, topic.clone());
        let log = state.logs.entry(topic).or_insert_with(|| Log {
            next: 0,
            touched,
            events: VecDeque::new(),
        });
        log.touched = touched;
        log.next = log.next.saturating_add(1);
        let seq = log.next;
        log.events.push_back(TopicEvent { seq, name, payload });
        while log.events.len() > self.retention {
            log.events.pop_front();
        }
        seq
    }

    fn replay_sync(&self, topic: &str, after: u64, limit: usize) -> Replay {
        let state = self.state.lock();
        let Some(log) = state.logs.get(topic) else {
            return Replay::default();
        };
        let truncated = match log.events.front() {
            Some(oldest) => oldest.seq > 1 && after < oldest.seq - 1,
            None => after < log.next,
        };
        let events: Vec<_> = log
            .events
            .iter()
            .filter(|event| event.seq > after)
            .take(limit)
            .cloned()
            .collect();
        let more = events.len() == limit && events.last().is_some_and(|event| event.seq < log.next);
        Replay {
            events,
            lagged: truncated || more,
        }
    }
}

impl ReliablePush for MemoryPush {
    fn append(
        &self,
        _ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<u64, AppErr>> {
        let seq = self.record(topic, name, payload);
        Box::pin(async move { Ok(seq) })
    }

    fn replay(
        &self,
        _ctx: AppCtx,
        topic: String,
        after: u64,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let replay = self.replay_sync(&topic, after, limit);
        Box::pin(async move { Ok(replay) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seq_is_per_topic_and_survives_retention_trimming() {
        let push = MemoryPush::new(3);
        for n in 1..=5 {
            let seq = push.record(
                "room.1".to_owned(),
                "Typing".to_owned(),
                serde_json::json!({ "n": n }),
            );
            assert_eq!(seq, n);
        }
        let replay = push.replay_sync("room.1", 0, 10);
        assert!(replay.lagged, "seq 1 and 2 fell out of the window");
        assert_eq!(
            replay
                .events
                .iter()
                .map(|event| event.seq)
                .collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
        assert_eq!(
            push.record("room.2".to_owned(), "Typing".to_owned(), Value::Null),
            1,
            "each topic has its own sequence"
        );
    }

    #[test]
    fn replay_returns_what_the_client_missed_and_never_repeats() {
        let push = MemoryPush::new(10);
        for n in 1..=4 {
            push.record(
                "room.1".to_owned(),
                "Typing".to_owned(),
                serde_json::json!({ "n": n }),
            );
        }
        let replay = push.replay_sync("room.1", 2, 10);
        assert!(!replay.lagged);
        assert_eq!(
            replay
                .events
                .iter()
                .map(|event| event.seq)
                .collect::<Vec<_>>(),
            vec![3, 4]
        );
    }

    #[test]
    fn a_replay_cut_by_the_limit_reports_lagged() {
        let push = MemoryPush::new(10);
        for n in 1..=5 {
            push.record(
                "room.1".to_owned(),
                "Typing".to_owned(),
                serde_json::json!({ "n": n }),
            );
        }
        let replay = push.replay_sync("room.1", 0, 2);
        assert!(replay.lagged, "there are more events than the limit");
        assert_eq!(replay.events.len(), 2);
    }

    #[test]
    fn an_unknown_topic_replays_nothing() {
        let push = MemoryPush::new(10);
        assert_eq!(push.replay_sync("room.9", 0, 10), Replay::default());
    }

    #[test]
    fn max_u64_resume_from_does_not_overflow() {
        let push = MemoryPush::new(3);
        for n in 1..=5 {
            push.record(
                "room.1".to_owned(),
                "Typing".to_owned(),
                serde_json::json!({ "n": n }),
            );
        }
        let replay = push.replay_sync("room.1", u64::MAX, 10);
        assert!(!replay.lagged);
        assert!(replay.events.is_empty());
    }

    #[test]
    fn topic_cache_evicts_least_recently_written_topics_when_full() {
        let push = MemoryPush::with_limits(4, 3);
        for id in ["a", "b", "c"] {
            push.record(id.to_owned(), "Ev".to_owned(), Value::Null);
        }
        push.record("a".to_owned(), "Ev".to_owned(), Value::Null);
        push.record("d".to_owned(), "Ev".to_owned(), Value::Null);
        assert_eq!(
            push.replay_sync("b", 0, 10),
            Replay::default(),
            "b was oldest untouched"
        );
        assert_eq!(
            push.replay_sync("a", 0, 10).events.len(),
            2,
            "a stayed because it was touched"
        );
        assert_eq!(push.replay_sync("c", 0, 10).events.len(), 1);
        assert_eq!(push.replay_sync("d", 0, 10).events.len(), 1);
    }
}
