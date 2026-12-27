//! 进程内有序集合：每个 key 维护成员的分数与名次，按 `(Reverse(score), member)` 排序。
//! 集合级 `expire` 设一个绝对期限，读写前清掉已到期的集合；容量按 key、成员与分数增量维护，计入 `memory_usage`。

mod order_tree;

use self::order_tree::OrderTree;
use super::LocalBackend;
use crate::cache::{CacheError, CacheUsage};
use std::cmp::Reverse;
use std::collections::HashMap;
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

#[derive(Default)]
pub(crate) struct SortedData {
    scores: HashMap<Arc<str>, i64>,
    ordered: OrderTree,
    members_bytes: u64,
    deadline: Option<Instant>,
}

impl SortedData {
    fn score(&self, member: &str) -> Option<i64> {
        self.scores.get(member).copied()
    }

    fn rank(&self, member: &str) -> Option<usize> {
        let &score = self.scores.get(member)?;
        self.ordered.rank(score, member)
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
        if let Some(data) = self.sets.get_mut(key)
            && let Some(slot) = data.scores.get_mut(member)
        {
            let old = *slot;
            let score = next(old).ok_or(CacheError::NotACounter)?;
            if old == score {
                return Ok(score);
            }
            *slot = score;
            let (_, name) = data
                .ordered
                .remove(old, member)
                .expect("existing member missing from order tree");
            data.ordered.insert((Reverse(score), name));
            return Ok(score);
        }
        let score = next(0).ok_or(CacheError::NotACounter)?;
        let delta = member.len() as u64 + MEMBER_OVERHEAD;
        let data = match self.sets.get_mut(key) {
            Some(data) if self.total_bytes.saturating_add(delta) <= limit => data,
            _ => self.reserve(key, delta, limit)?,
        };
        let name: Arc<str> = Arc::from(member);
        data.scores.insert(name.clone(), score);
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
            if let (Some(now), Some(deadline)) = (now, data.deadline)
                && deadline <= now
            {
                continue;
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
        Ok(data.ordered.top(n))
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
        data.ordered.remove(old, &arc_key);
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
