//! 进程内有序集合：每个 key 维护 `member -> score` 索引与按 `(Reverse(score), member)` 排好序的 `BTreeSet`。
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

#[derive(Default)]
pub(crate) struct SortedData {
    scores: HashMap<Arc<str>, i64>,
    ordered: BTreeSet<(Reverse<i64>, Arc<str>)>,
    members_bytes: u64,
    deadline: Option<Instant>,
}

impl SortedState {
    fn purge_if_expired(&mut self, key: &str) {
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

    fn fits(&mut self, extra: u64, max_bytes: u64) -> bool {
        if self.total_bytes.saturating_add(extra) <= max_bytes {
            return true;
        }
        self.purge_all_expired();
        self.total_bytes.saturating_add(extra) <= max_bytes
    }

    fn entry_mut(&mut self, key: &str) -> &mut SortedData {
        self.purge_if_expired(key);
        if !self.sets.contains_key(key) {
            self.total_bytes += key.len() as u64;
            self.sets.insert(key.to_owned(), SortedData::default());
        }
        self.sets.get_mut(key).expect("key was just inserted")
    }

    fn get_live(&mut self, key: &str) -> Option<&SortedData> {
        self.purge_if_expired(key);
        self.sets.get(key)
    }

    fn upsert(&mut self, key: &str, member: &str, score: i64) {
        let data = self.entry_mut(key);
        if let Some((arc_key, old_score)) = data.scores.get_key_value(member) {
            let old_score = *old_score;
            if old_score == score {
                return;
            }
            let arc_key = arc_key.clone();
            data.ordered.remove(&(Reverse(old_score), arc_key.clone()));
            data.scores.insert(arc_key.clone(), score);
            data.ordered.insert((Reverse(score), arc_key));
            return;
        }
        let arc_key: Arc<str> = Arc::from(member);
        let delta = member.len() as u64 + MEMBER_OVERHEAD;
        data.scores.insert(arc_key.clone(), score);
        data.ordered.insert((Reverse(score), arc_key));
        data.members_bytes += delta;
        self.total_bytes += delta;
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
        let mut state = self.sorted.state();
        state.purge_if_expired(key);
        let extra = match state
            .sets
            .get(key)
            .is_some_and(|data| data.scores.contains_key(member))
        {
            true => 0,
            false => member.len() as u64 + MEMBER_OVERHEAD,
        };
        if !state.fits(extra, self.max_bytes) {
            return Err(CacheError::ValueTooLarge);
        }
        state.upsert(key, member, score);
        Ok(())
    }

    pub(crate) fn sorted_incr(
        &self,
        key: &str,
        member: &str,
        delta: i64,
    ) -> Result<i64, CacheError> {
        let mut state = self.sorted.state();
        state.purge_if_expired(key);
        let existing = state
            .sets
            .get(key)
            .and_then(|data| data.scores.get(member).copied());
        let extra = match existing {
            Some(_) => 0,
            None => member.len() as u64 + MEMBER_OVERHEAD,
        };
        if !state.fits(extra, self.max_bytes) {
            return Err(CacheError::ValueTooLarge);
        }
        let next = existing
            .unwrap_or_default()
            .checked_add(delta)
            .ok_or(CacheError::NotACounter)?;
        state.upsert(key, member, next);
        Ok(next)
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
        let mut state = self.sorted.state();
        let Some(data) = state.get_live(key) else {
            return Ok(None);
        };
        let Some(&score) = data.scores.get(member) else {
            return Ok(None);
        };
        let rank = data
            .ordered
            .iter()
            .take_while(|(Reverse(cand_score), cand_member)| {
                *cand_score > score || (*cand_score == score && cand_member.as_ref() < member)
            })
            .count();
        Ok(Some(rank))
    }

    pub(crate) fn sorted_score(&self, key: &str, member: &str) -> Result<Option<i64>, CacheError> {
        let mut state = self.sorted.state();
        Ok(state
            .get_live(key)
            .and_then(|data| data.scores.get(member).copied()))
    }

    pub(crate) fn sorted_remove(&self, key: &str, member: &str) -> Result<bool, CacheError> {
        let mut state = self.sorted.state();
        state.purge_if_expired(key);
        let Some(data) = state.sets.get_mut(key) else {
            return Ok(false);
        };
        let Some((arc_key, old_score)) = data.scores.remove_entry(member) else {
            return Ok(false);
        };
        let delta = arc_key.len() as u64 + MEMBER_OVERHEAD;
        data.ordered.remove(&(Reverse(old_score), arc_key));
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
