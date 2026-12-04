//! 内存后端：序号与保留日志都在本进程，只适合单进程与测试；进程重启后序号从 1 重新开始。

use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{ReliablePush, Replay, TopicEvent};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

/// 内存后端缓存的最大 topic 数，超出时淘汰最久未写入的 topic，防随机 topic 名打爆内存。
pub(crate) const MAX_TOPICS: usize = 10_000;

struct RecordedEvent {
    event: TopicEvent,
    expires_at: Instant,
}

struct Log {
    next: u64,
    touched: u64,
    events: VecDeque<RecordedEvent>,
}

#[derive(Default)]
struct State {
    clock: u64,
    logs: HashMap<String, Log>,
    order: BTreeMap<u64, String>,
}

pub(crate) struct MemoryPush {
    retention: usize,
    ttl: Duration,
    max_topics: usize,
    state: Mutex<State>,
}

impl MemoryPush {
    pub(crate) fn new(retention: usize, ttl: Duration) -> Self {
        Self::with_limits(retention, ttl, MAX_TOPICS)
    }

    pub(crate) fn with_limits(retention: usize, ttl: Duration, max_topics: usize) -> Self {
        Self {
            retention: retention.max(1),
            ttl,
            max_topics: max_topics.max(1),
            state: Mutex::new(State::default()),
        }
    }

    fn record(&self, topic: String, name: String, payload: Value) -> u64 {
        self.record_at(topic, name, payload, kxed_core::clock::instant())
    }

    fn record_at(&self, topic: String, name: String, payload: Value, now: Instant) -> u64 {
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
        prune_expired(log, now);
        log.next = log.next.saturating_add(1);
        let seq = log.next;
        log.events.push_back(RecordedEvent {
            event: TopicEvent { seq, name, payload },
            expires_at: now + self.ttl,
        });
        while log.events.len() > self.retention {
            log.events.pop_front();
        }
        seq
    }

    fn replay_sync(&self, topic: &str, after: u64, limit: usize) -> Replay {
        self.replay_at(topic, after, limit, kxed_core::clock::instant())
    }

    fn replay_at(&self, topic: &str, after: u64, limit: usize, now: Instant) -> Replay {
        let mut state = self.state.lock();
        let Some(log) = state.logs.get_mut(topic) else {
            return if after > 0 {
                Replay {
                    events: Vec::new(),
                    lagged: true,
                }
            } else {
                Replay::default()
            };
        };
        prune_expired(log, now);
        if after > log.next {
            return Replay {
                events: Vec::new(),
                lagged: true,
            };
        }
        if after == log.next {
            return Replay::default();
        }
        let truncated = match log.events.front() {
            Some(oldest) => oldest.event.seq > 1 && after < oldest.event.seq - 1,
            None => after < log.next,
        };
        let events: Vec<_> = log
            .events
            .iter()
            .filter(|entry| entry.event.seq > after)
            .take(limit)
            .map(|entry| entry.event.clone())
            .collect();
        let more = if limit == 0 {
            log.next > after
        } else {
            events.len() == limit && events.last().is_some_and(|event| event.seq < log.next)
        };
        Replay {
            events,
            lagged: truncated || more,
        }
    }
}

fn prune_expired(log: &mut Log, now: Instant) {
    while log
        .events
        .front()
        .is_some_and(|entry| entry.expires_at <= now)
    {
        log.events.pop_front();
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

    const DEFAULT_TTL: Duration = Duration::from_secs(60);

    #[test]
    fn seq_is_per_topic_and_survives_retention_trimming() {
        let push = MemoryPush::new(3, DEFAULT_TTL);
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
        let push = MemoryPush::new(10, DEFAULT_TTL);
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
        let push = MemoryPush::new(10, DEFAULT_TTL);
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
    fn an_unknown_topic_replays_nothing_from_zero_and_lags_for_nonzero_cursor() {
        let push = MemoryPush::new(10, DEFAULT_TTL);
        assert_eq!(push.replay_sync("room.9", 0, 10), Replay::default());
        assert_eq!(
            push.replay_sync("room.9", 1, 10),
            Replay {
                events: Vec::new(),
                lagged: true,
            }
        );
    }

    #[test]
    fn resume_from_past_latest_reports_lagged_without_overflow() {
        let push = MemoryPush::new(3, DEFAULT_TTL);
        for n in 1..=5 {
            push.record(
                "room.1".to_owned(),
                "Typing".to_owned(),
                serde_json::json!({ "n": n }),
            );
        }
        for cursor in [6, 100, u64::MAX] {
            let replay = push.replay_sync("room.1", cursor, 10);
            assert!(replay.lagged, "cursor {cursor} > latest 5 must lag");
            assert!(replay.events.is_empty());
        }
    }

    #[test]
    fn expired_events_are_pruned_and_never_replayed() {
        let push = MemoryPush::new(10, Duration::from_secs(10));
        let start = Instant::now();
        push.record_at(
            "room.1".to_owned(),
            "Typing".to_owned(),
            serde_json::json!({ "n": 1 }),
            start,
        );
        push.record_at(
            "room.1".to_owned(),
            "Typing".to_owned(),
            serde_json::json!({ "n": 2 }),
            start + Duration::from_secs(6),
        );

        let mid = start + Duration::from_secs(11);
        let from_zero = push.replay_at("room.1", 0, 10, mid);
        assert!(from_zero.lagged, "seq 1 expired before replay");
        assert_eq!(
            from_zero.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![2]
        );

        let from_one = push.replay_at("room.1", 1, 10, mid);
        assert!(!from_one.lagged);
        assert_eq!(
            from_one.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![2]
        );

        let after_all = start + Duration::from_secs(20);
        let stale = push.replay_at("room.1", 0, 10, after_all);
        assert!(stale.lagged, "all events expired");
        assert!(stale.events.is_empty());

        let caught_up = push.replay_at("room.1", 2, 10, after_all);
        assert!(!caught_up.lagged);
        assert!(caught_up.events.is_empty());
    }

    #[test]
    fn topic_cache_evicts_least_recently_written_topics_when_full() {
        let push = MemoryPush::with_limits(4, DEFAULT_TTL, 3);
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
