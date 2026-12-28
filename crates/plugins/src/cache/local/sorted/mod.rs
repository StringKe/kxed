//! 进程内有序集合：每个 key 维护成员的分数与名次，按 `(Reverse(score), member)` 排序。
//! 集合级 `expire` 设一个绝对期限，读写前清掉已到期的集合；容量按 key、成员与分数增量维护，计入 `memory_usage`。

mod ops;
mod order_tree;

use self::order_tree::OrderTree;
use crate::cache::{CacheError, CacheUsage};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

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
