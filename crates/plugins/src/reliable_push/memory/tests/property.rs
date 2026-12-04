//! 状态机属性测试：覆盖主题代际游标、同代缺号检测、保留窗口/TTL 裁剪与 LRU 淘汰（对应 fix f0a919c95）。

use super::super::MemoryPush;
use crate::proptest_support::run_cases;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

struct ModelLog {
    next: u64,
    epoch: String,
    touched: u64,
    events: VecDeque<(u64, String, u64, Instant)>,
}

struct Model {
    retention: usize,
    ttl: Duration,
    max_topics: usize,
    clock: u64,
    logs: HashMap<String, ModelLog>,
    order: BTreeMap<u64, String>,
}

impl Model {
    fn new(retention: usize, ttl: Duration, max_topics: usize) -> Self {
        Self {
            retention,
            ttl,
            max_topics,
            clock: 0,
            logs: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn record(
        &mut self,
        topic: String,
        name: String,
        val: u64,
        now: Instant,
        actual_epoch: &str,
    ) -> u64 {
        if !self.logs.contains_key(&topic) {
            while self.logs.len() >= self.max_topics {
                if let Some((_, oldest)) = self.order.pop_first() {
                    self.logs.remove(&oldest);
                } else {
                    break;
                }
            }
        }
        self.clock += 1;
        let touched = self.clock;
        if let Some(prev) = self.logs.get(&topic).map(|l| l.touched) {
            self.order.remove(&prev);
        }
        self.order.insert(touched, topic.clone());
        let log = self.logs.entry(topic).or_insert_with(|| ModelLog {
            next: 0,
            epoch: actual_epoch.to_owned(),
            touched,
            events: VecDeque::new(),
        });
        log.touched = touched;
        while log.events.front().is_some_and(|e| e.3 <= now) {
            log.events.pop_front();
        }
        log.next += 1;
        log.events.push_back((log.next, name, val, now + self.ttl));
        while log.events.len() > self.retention {
            log.events.pop_front();
        }
        log.next
    }
}

#[test]
fn memory_push_state_machine_matches_epoch_and_gap_reference_model() {
    let topics = ["orders", "chat:1", "billing", "audit", "metrics"];
    run_cases(200, 0x51a7_e001, |rng, seed| {
        let retention = rng.range(1, 5);
        let ttl = Duration::from_secs(rng.range(2, 10) as u64);
        let max_topics = rng.range(2, 4);
        let push = MemoryPush::with_limits(retention, ttl, max_topics);
        let mut model = Model::new(retention, ttl, max_topics);
        let mut now = Instant::now();
        let mut known_epochs: Vec<String> = vec!["stale-epoch".to_owned()];

        for step in 0..40 {
            match rng.usize(10) {
                0..=4 => {
                    let topic = (*rng.choose(&topics)).to_owned();
                    let name = format!("ev_{step}");
                    let val = rng.next_u64() % 1000;
                    let (seq, epoch) = push.record_at(topic.clone(), name.clone(), json!(val), now);
                    let expected_seq = model.record(topic.clone(), name, val, now, &epoch);
                    assert_eq!(seq, expected_seq, "seed={seed} step={step} topic={topic}");
                    assert_eq!(
                        epoch, model.logs[&topic].epoch,
                        "seed={seed} step={step} epoch must stay stable within active topic"
                    );
                    if !known_epochs.contains(&epoch) {
                        known_epochs.push(epoch);
                    }
                    assert!(model.logs.len() <= max_topics);
                }
                5..=7 => {
                    let topic = *rng.choose(&topics);
                    let after = match rng.usize(4) {
                        0 => 0,
                        1 => model.logs.get(topic).map_or(1, |l| l.next),
                        2 => model
                            .logs
                            .get(topic)
                            .map_or(2, |l| l.next + rng.range(1, 3) as u64),
                        _ => rng.range(0, 12) as u64,
                    };
                    let client_epoch: Option<String> = match rng.usize(3) {
                        0 => None,
                        1 => model.logs.get(topic).map(|l| l.epoch.clone()),
                        _ => Some(rng.choose(&known_epochs).clone()),
                    };
                    let limit = rng.range(0, 6);
                    let replay = push.replay_at(topic, after, client_epoch.as_deref(), limit, now);

                    let Some(log) = model.logs.get_mut(topic) else {
                        let expected_lag = after > 0 || client_epoch.is_some();
                        assert_eq!(replay.lagged, expected_lag, "seed={seed} step={step}");
                        assert!(replay.events.is_empty(), "seed={seed} step={step}");
                        continue;
                    };
                    while log.events.front().is_some_and(|e| e.3 <= now) {
                        log.events.pop_front();
                    }
                    assert_eq!(replay.epoch.as_deref(), Some(log.epoch.as_str()));

                    let wrong_epoch = client_epoch.as_deref().is_some_and(|e| e != log.epoch);
                    if wrong_epoch || after > log.next {
                        assert!(replay.lagged, "seed={seed} step={step} must flag lagged");
                        assert!(replay.events.is_empty(), "seed={seed} step={step}");
                        continue;
                    }
                    if after == log.next {
                        assert!(!replay.lagged, "seed={seed} step={step}");
                        assert!(replay.events.is_empty(), "seed={seed} step={step}");
                        continue;
                    }

                    let truncated = match log.events.front() {
                        Some(oldest) => oldest.0 > 1 && after < oldest.0 - 1,
                        None => after < log.next,
                    };
                    let expected_seqs: Vec<u64> = log
                        .events
                        .iter()
                        .filter(|e| e.0 > after)
                        .take(limit)
                        .map(|e| e.0)
                        .collect();
                    let more = if limit == 0 {
                        log.next > after
                    } else {
                        expected_seqs.len() == limit
                            && expected_seqs.last().is_some_and(|&s| s < log.next)
                    };
                    assert_eq!(replay.lagged, truncated || more, "seed={seed} step={step}");
                    let actual_seqs: Vec<u64> = replay.events.iter().map(|e| e.seq).collect();
                    assert_eq!(actual_seqs, expected_seqs, "seed={seed} step={step}");
                }
                _ => {
                    now += Duration::from_secs(rng.range(1, 5) as u64);
                }
            }
        }
    });
}
