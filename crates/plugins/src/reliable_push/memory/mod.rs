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
    epoch: String,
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

    fn record(&self, topic: String, name: String, payload: Value) -> (u64, String) {
        self.record_at(topic, name, payload, kxed_core::clock::instant())
    }

    fn record_at(
        &self,
        topic: String,
        name: String,
        payload: Value,
        now: Instant,
    ) -> (u64, String) {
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
            epoch: super::new_epoch(),
            touched,
            events: VecDeque::new(),
        });
        log.touched = touched;
        prune_expired(log, now);
        log.next = log.next.saturating_add(1);
        let seq = log.next;
        let epoch = log.epoch.clone();
        log.events.push_back(RecordedEvent {
            event: TopicEvent {
                seq,
                epoch: Some(epoch.clone()),
                name,
                payload,
            },
            expires_at: now + self.ttl,
        });
        while log.events.len() > self.retention {
            log.events.pop_front();
        }
        (seq, epoch)
    }

    fn replay_sync(&self, topic: &str, after: u64, epoch: Option<&str>, limit: usize) -> Replay {
        self.replay_at(topic, after, epoch, limit, kxed_core::clock::instant())
    }

    fn replay_at(
        &self,
        topic: &str,
        after: u64,
        client_epoch: Option<&str>,
        limit: usize,
        now: Instant,
    ) -> Replay {
        let mut state = self.state.lock();
        let Some(log) = state.logs.get_mut(topic) else {
            return if after > 0 || client_epoch.is_some() {
                Replay {
                    events: Vec::new(),
                    lagged: true,
                    epoch: None,
                }
            } else {
                Replay::default()
            };
        };
        prune_expired(log, now);
        let current_epoch = Some(log.epoch.clone());
        if client_epoch.is_some_and(|epoch| epoch != log.epoch) {
            return Replay {
                events: Vec::new(),
                lagged: true,
                epoch: current_epoch,
            };
        }
        if after > log.next {
            return Replay {
                events: Vec::new(),
                lagged: true,
                epoch: current_epoch,
            };
        }
        if after == log.next {
            return Replay {
                events: Vec::new(),
                lagged: false,
                epoch: current_epoch,
            };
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
            epoch: current_epoch,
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
    fn is_process_local(&self) -> bool {
        true
    }

    fn append(
        &self,
        _ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<u64, AppErr>> {
        let (seq, _) = self.record(topic, name, payload);
        Box::pin(async move { Ok(seq) })
    }

    fn append_with_epoch(
        &self,
        _ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<(u64, Option<String>), AppErr>> {
        let (seq, epoch) = self.record(topic, name, payload);
        Box::pin(async move { Ok((seq, Some(epoch))) })
    }

    fn replay(
        &self,
        _ctx: AppCtx,
        topic: String,
        after: u64,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let replay = self.replay_sync(&topic, after, None, limit);
        Box::pin(async move { Ok(replay) })
    }

    fn replay_with_epoch(
        &self,
        _ctx: AppCtx,
        topic: String,
        after: u64,
        epoch: Option<String>,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let replay = self.replay_sync(&topic, after, epoch.as_deref(), limit);
        Box::pin(async move { Ok(replay) })
    }
}

#[cfg(test)]
mod tests;
