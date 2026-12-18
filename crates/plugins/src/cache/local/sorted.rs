//! 进程内有序集合：每个 key 维护成员的分数与名次，按 `(Reverse(score), member)` 排序。
//! 集合级 `expire` 设一个绝对期限，读写前清掉已到期的集合；容量按 key、成员与分数增量维护，计入 `memory_usage`。

use super::LocalBackend;
use crate::cache::{CacheError, CacheUsage};
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// 每个成员在容量统计里的固定开销：成员名加一个分数。
const MEMBER_OVERHEAD: u64 = 9;

#[derive(Default)]
pub(crate) struct LocalSorted {
    state: Mutex<SortedState>,
}

#[derive(Default)]
pub(crate) struct SortedState {
    sets: HashMap<String, SortedData>,
    total_bytes: u64,
    with_deadline: usize,
}

struct Standing {
    score: i64,
    rank: usize,
}

#[derive(Default)]
pub(crate) struct SortedData {
    scores: HashMap<Arc<str>, Standing>,
    ordered: BTreeSet<(Reverse<i64>, Arc<str>)>,
    /// None 表示名次有效。写后累计扫描一轮才重建，避免读写交替时每次都更新全榜。
    scanned: Option<usize>,
    members_bytes: u64,
    deadline: Option<Instant>,
}

impl SortedData {
    fn score(&self, member: &str) -> Option<i64> {
        self.scores.get(member).map(|entry| entry.score)
    }

    fn rank(&mut self, member: &str) -> Option<usize> {
        if let Some(scanned) = &mut self.scanned {
            let entry = self.scores.get(member)?;
            if *scanned < self.scores.len() {
                let rank = self.ordered.iter().position(|(Reverse(score), name)| {
                    *score == entry.score && name.as_ref() == member
                })?;
                *scanned += rank + 1;
                return Some(rank);
            }
            for (rank, (_, name)) in self.ordered.iter().enumerate() {
                self.scores.get_mut(name).expect("missing member").rank = rank;
            }
            self.scanned = None;
        }
        self.scores.get(member).map(|entry| entry.rank)
    }
}

impl SortedState {
    fn purge_if_expired(&mut self, key: &str) {
        if self.with_deadline == 0 {
            return;
        }
        let expired = self
            .sets
            .get(key)
            .and_then(|data| data.deadline)
            .is_some_and(|deadline| deadline <= Instant::now());
        if expired {
            self.remove_set(key);
        }
    }

    fn purge_all_expired(&mut self) {
        if self.with_deadline == 0 {
            return;
        }
        let now = Instant::now();
        let mut removed_bytes = 0u64;
        let mut removed_deadlines = 0usize;
        self.sets.retain(|key, data| {
            if data.deadline.is_some_and(|deadline| deadline <= now) {
                removed_bytes += key.len() as u64 + data.members_bytes;
                removed_deadlines += 1;
                false
            } else {
                true
            }
        });
        self.total_bytes = self.total_bytes.saturating_sub(removed_bytes);
        self.with_deadline = self.with_deadline.saturating_sub(removed_deadlines);
    }

    fn remove_set(&mut self, key: &str) {
        if let Some(data) = self.sets.remove(key) {
            self.total_bytes = self
                .total_bytes
                .saturating_sub(key.len() as u64 + data.members_bytes);
            if data.deadline.is_some() {
                self.with_deadline = self.with_deadline.saturating_sub(1);
            }
        }
    }

    fn get_live(&mut self, key: &str) -> Option<&mut SortedData> {
        self.purge_if_expired(key);
        self.sets.get_mut(key)
    }

    fn update(
        &mut self,
        key: &str,
        member: &str,
        limit: u64,
        next: impl FnOnce(i64) -> Option<i64>,
    ) -> Result<i64, CacheError> {
        self.purge_if_expired(key);
        let current = self.sets.get_mut(key);
        let previous = current
            .as_ref()
            .and_then(|data| data.scores.get_key_value(member));
        let score =
            next(previous.map_or(0, |(_, old)| old.score)).ok_or(CacheError::NotACounter)?;
        let (name, delta, old_score) = match previous {
            Some((_, old)) if old.score == score => return Ok(score),
            Some((name, old)) => (Some(name.clone()), 0, Some(old.score)),
            None => (None, member.len() as u64 + MEMBER_OVERHEAD, None),
        };
        let data = match current {
            Some(data) if self.total_bytes.saturating_add(delta) <= limit => data,
            _ => self.reserve(key, delta, limit)?,
        };
        let name = name.unwrap_or_else(|| Arc::from(member));
        if let Some(old) = old_score {
            data.ordered.remove(&(Reverse(old), name.clone()));
        }
        data.scanned = Some(0);
        data.scores
            .insert(name.clone(), Standing { score, rank: 0 });
        data.ordered.insert((Reverse(score), name));
        data.members_bytes += delta;
        self.total_bytes += delta;
        Ok(score)
    }

    fn reserve(
        &mut self,
        key: &str,
        delta: u64,
        limit: u64,
    ) -> Result<&mut SortedData, CacheError> {
        let key_size = key.len() as u64;
        if self
            .total_bytes
            .saturating_add(delta)
            .saturating_add(key_size)
            > limit
        {
            self.purge_all_expired();
        }
        let fresh = !self.sets.contains_key(key);
        let extra = delta.saturating_add(if fresh { key_size } else { 0 });
        if self.total_bytes.saturating_add(extra) > limit {
            return Err(CacheError::ValueTooLarge);
        }
        if fresh {
            self.total_bytes += key_size;
            self.sets.insert(key.to_owned(), SortedData::default());
        }
        Ok(self.sets.get_mut(key).expect("key was just inserted"))
    }
}

impl LocalSorted {
    pub(crate) fn state(&self) -> MutexGuard<'_, SortedState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn usage(&self) -> CacheUsage {
        let state = self.state();
        let now = (state.with_deadline > 0).then(Instant::now);
        let mut usage = CacheUsage {
            entries: 0,
            weighted_bytes: 0,
        };
        for (key, data) in &state.sets {
            if let (Some(now), Some(deadline)) = (now, data.deadline) {
                if deadline <= now {
                    continue;
                }
            }
            usage.entries += 1 + data.scores.len() as u64;
            usage.weighted_bytes += key.len() as u64 + data.members_bytes;
        }
        usage
    }
}

impl LocalBackend {
    pub(crate) fn sorted_add(&self, key: &str, member: &str, score: i64) -> Result<(), CacheError> {
        self.sorted
            .state()
            .update(key, member, self.max_bytes, |_| Some(score))
            .map(drop)
    }

    pub(crate) fn sorted_incr(
        &self,
        key: &str,
        member: &str,
        delta: i64,
    ) -> Result<i64, CacheError> {
        self.sorted
            .state()
            .update(key, member, self.max_bytes, |score| {
                score.checked_add(delta)
            })
    }

    pub(crate) fn sorted_top(&self, key: &str, n: usize) -> Result<Vec<(String, i64)>, CacheError> {
        let mut state = self.sorted.state();
        let Some(data) = state.get_live(key) else {
            return Ok(Vec::new());
        };
        Ok(data
            .ordered
            .iter()
            .take(n)
            .map(|(Reverse(score), member)| (member.to_string(), *score))
            .collect())
    }

    pub(crate) fn sorted_rank(&self, key: &str, member: &str) -> Result<Option<usize>, CacheError> {
        Ok(self
            .sorted
            .state()
            .get_live(key)
            .and_then(|data| data.rank(member)))
    }

    pub(crate) fn sorted_score(&self, key: &str, member: &str) -> Result<Option<i64>, CacheError> {
        Ok(self
            .sorted
            .state()
            .get_live(key)
            .and_then(|data| data.score(member)))
    }

    pub(crate) fn sorted_remove(&self, key: &str, member: &str) -> Result<bool, CacheError> {
        let mut state = self.sorted.state();
        state.purge_if_expired(key);
        let Some(data) = state.sets.get_mut(key) else {
            return Ok(false);
        };
        let Some((arc_key, old)) = data.scores.remove_entry(member) else {
            return Ok(false);
        };
        let delta = arc_key.len() as u64 + MEMBER_OVERHEAD;
        data.scanned = Some(0);
        data.ordered.remove(&(Reverse(old.score), arc_key));
        data.members_bytes = data.members_bytes.saturating_sub(delta);
        let empty = data.scores.is_empty();
        state.total_bytes = state.total_bytes.saturating_sub(delta);
        if empty {
            state.remove_set(key);
        }
        Ok(true)
    }

    pub(crate) fn sorted_expire(&self, key: &str, ttl: Duration) -> Result<bool, CacheError> {
        let mut state = self.sorted.state();
        state.purge_if_expired(key);
        let Some(data) = state.sets.get_mut(key) else {
            return Ok(false);
        };
        if data.scores.is_empty() {
            return Ok(false);
        }
        let had_deadline = data.deadline.is_some();
        let next_deadline = Instant::now().checked_add(ttl);
        data.deadline = next_deadline;
        match (had_deadline, next_deadline.is_some()) {
            (false, true) => state.with_deadline += 1,
            (true, false) => state.with_deadline = state.with_deadline.saturating_sub(1),
            _ => {}
        }
        Ok(true)
    }

    pub(crate) fn sorted_clear(&self, key: &str) -> Result<(), CacheError> {
        self.sorted.state().remove_set(key);
        Ok(())
    }
}
