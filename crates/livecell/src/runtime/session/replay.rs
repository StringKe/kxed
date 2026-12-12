//! 单 session 的有界推送回放环：按递增 `seq` 保留最近若干条 `SessionPush`，支持 SSE `Last-Event-ID` 断线补发。

use super::SessionPush;
use std::collections::VecDeque;

/// 每个 session 回放环默认保留的推送条数。
pub(in crate::runtime) const DEFAULT_PUSH_REPLAY_CAPACITY: usize = 64;

/// `Last-Event-ID` 回放结果。
#[derive(Debug)]
pub enum PushReplay {
    /// 客户端未落后：按序返回所有 `seq > last_seq` 且作用于目标页的推送（可为空）。
    Events(Vec<SessionPush>),
    /// 游标已被淘汰、超过当前最新 `seq`，或窗口内含落后标记：客户端需按 `topic_lagged` 平滑刷新。
    Lagged,
}

/// 有界推送回放环；只保存脱离通道字节预算的 `SessionPush` 副本，避免阻塞实时通道回收。
pub(in crate::runtime) struct PushReplayRing {
    capacity: usize,
    entries: VecDeque<SessionPush>,
    latest_seq: u64,
    evicted_through: u64,
}

impl PushReplayRing {
    pub(in crate::runtime) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: VecDeque::new(),
            latest_seq: 0,
            evicted_through: 0,
        }
    }

    pub(in crate::runtime) fn record(&mut self, push: SessionPush) {
        let seq = push.seq();
        self.latest_seq = self.latest_seq.max(seq);
        self.entries.push_back(push);
        while self.entries.len() > self.capacity {
            if let Some(evicted) = self.entries.pop_front() {
                self.evicted_through = self.evicted_through.max(evicted.seq());
            }
        }
    }

    pub(in crate::runtime) fn latest_seq(&self) -> u64 {
        self.latest_seq
    }

    pub(in crate::runtime) fn replay_since(&self, last_seq: u64, page: &str) -> PushReplay {
        if last_seq > self.latest_seq {
            return PushReplay::Lagged;
        }
        if last_seq == self.latest_seq {
            return PushReplay::Events(Vec::new());
        }
        if last_seq < self.evicted_through {
            return PushReplay::Lagged;
        }
        let mut events = Vec::new();
        for entry in &self.entries {
            if entry.seq() <= last_seq || !entry.applies_to(page) {
                continue;
            }
            if entry.is_lagged() {
                return PushReplay::Lagged;
            }
            events.push(entry.clone());
        }
        PushReplay::Events(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::delivery::EffectDelivery;
    use crate::Effect;
    use std::collections::HashSet;
    use std::sync::Arc;

    fn sample_push(seq: u64, pages: &[&str]) -> SessionPush {
        let pages: HashSet<String> = pages.iter().map(|page| (*page).to_string()).collect();
        let delivery = Arc::new(EffectDelivery::new(Effect::Morph {
            target: "region".to_string(),
            html: format!("<div>event-{seq}</div>"),
        }));
        SessionPush::for_replay_test(seq, pages, Some(delivery))
    }

    #[test]
    fn replays_only_matching_page_events_after_last_seq() {
        let mut ring = PushReplayRing::new(4);
        ring.record(sample_push(1, &["page-a"]));
        ring.record(sample_push(2, &["page-b"]));
        ring.record(sample_push(3, &["page-a", "page-b"]));

        match ring.replay_since(1, "page-a") {
            PushReplay::Events(events) => {
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].seq(), 3);
            }
            PushReplay::Lagged => panic!("expected replay events"),
        }
        match ring.replay_since(3, "page-a") {
            PushReplay::Events(events) => assert!(events.is_empty()),
            PushReplay::Lagged => panic!("expected empty up-to-date replay"),
        }
    }

    #[test]
    fn overflow_returns_lagged_while_exact_eviction_boundary_replays() {
        let mut ring = PushReplayRing::new(2);
        ring.record(sample_push(1, &["page-a"]));
        ring.record(sample_push(2, &["page-a"]));
        ring.record(sample_push(3, &["page-a"]));

        assert!(matches!(ring.replay_since(0, "page-a"), PushReplay::Lagged));
        assert!(matches!(ring.replay_since(4, "page-a"), PushReplay::Lagged));
        match ring.replay_since(1, "page-a") {
            PushReplay::Events(events) => {
                let seqs: Vec<u64> = events.iter().map(SessionPush::seq).collect();
                assert_eq!(seqs, vec![2, 3]);
            }
            PushReplay::Lagged => panic!("expected events 2 and 3"),
        }
    }

    #[test]
    fn lagged_marker_in_window_triggers_lagged_replay() {
        let mut ring = PushReplayRing::new(4);
        ring.record(sample_push(1, &["page-a"]));
        let pages: HashSet<String> = ["page-a".to_string()].into();
        ring.record(SessionPush::for_replay_test(2, pages, None));

        assert!(matches!(ring.replay_since(1, "page-a"), PushReplay::Lagged));
    }
}
