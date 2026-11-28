//! 进程内有序集合：每个 key 一组 `member -> score`，读的时候按分数排序。
//! 集合级 `expire` 设一个绝对期限，读写前清掉已到期的集合；容量按 key、成员与分数估算，计入 `memory_usage`。

use super::LocalBackend;
use crate::cache::{CacheError, CacheUsage};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// 每个成员在容量统计里的固定开销：成员名加一个分数。
const MEMBER_OVERHEAD: u64 = 9;

#[derive(Default)]
pub(crate) struct LocalSorted {
    sets: Mutex<HashMap<String, SortedData>>,
}

#[derive(Default)]
pub(crate) struct SortedData {
    pub(crate) scores: HashMap<String, i64>,
    pub(crate) deadline: Option<Instant>,
}

impl LocalSorted {
    pub(crate) fn sets(&self) -> MutexGuard<'_, HashMap<String, SortedData>> {
        self.sets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn usage(&self) -> CacheUsage {
        let sets = self.sets();
        let now = Instant::now();
        let mut usage = CacheUsage {
            entries: 0,
            weighted_bytes: 0,
        };
        for (key, data) in sets.iter() {
            if data.deadline.is_some_and(|deadline| deadline <= now) {
                continue;
            }
            usage.entries += 1 + data.scores.len() as u64;
            usage.weighted_bytes += data_bytes(key, data);
        }
        usage
    }
}

fn data_bytes(key: &str, data: &SortedData) -> u64 {
    let members: u64 = data
        .scores
        .keys()
        .map(|member| member.len() as u64 + MEMBER_OVERHEAD)
        .sum();
    key.len() as u64 + members
}

impl LocalBackend {
    fn sorted_entry<'a>(
        sets: &'a mut HashMap<String, SortedData>,
        key: &str,
    ) -> &'a mut SortedData {
        let now = Instant::now();
        if sets
            .get(key)
            .is_some_and(|data| data.deadline.is_some_and(|deadline| deadline <= now))
        {
            sets.remove(key);
        }
        sets.entry(key.to_owned()).or_default()
    }

    fn sorted_fits(&self, sets: &HashMap<String, SortedData>, extra: u64) -> bool {
        let now = Instant::now();
        let used: u64 = sets
            .iter()
            .filter(|(_, data)| !data.deadline.is_some_and(|deadline| deadline <= now))
            .map(|(key, data)| data_bytes(key, data))
            .sum();
        used + extra <= self.max_bytes
    }

    pub(crate) fn sorted_add(&self, key: &str, member: &str, score: i64) -> Result<(), CacheError> {
        let mut sets = self.sorted.sets();
        let extra = match sets
            .get(key)
            .is_some_and(|data| data.scores.contains_key(member))
        {
            true => 0,
            false => member.len() as u64 + MEMBER_OVERHEAD,
        };
        if !self.sorted_fits(&sets, extra) {
            return Err(CacheError::ValueTooLarge);
        }
        Self::sorted_entry(&mut sets, key)
            .scores
            .insert(member.to_owned(), score);
        Ok(())
    }

    pub(crate) fn sorted_incr(
        &self,
        key: &str,
        member: &str,
        delta: i64,
    ) -> Result<i64, CacheError> {
        let mut sets = self.sorted.sets();
        let extra = match sets
            .get(key)
            .is_some_and(|data| data.scores.contains_key(member))
        {
            true => 0,
            false => member.len() as u64 + MEMBER_OVERHEAD,
        };
        if !self.sorted_fits(&sets, extra) {
            return Err(CacheError::ValueTooLarge);
        }
        let scores = &mut Self::sorted_entry(&mut sets, key).scores;
        let next = scores
            .get(member)
            .copied()
            .unwrap_or_default()
            .checked_add(delta)
            .ok_or(CacheError::NotACounter)?;
        scores.insert(member.to_owned(), next);
        Ok(next)
    }

    pub(crate) fn sorted_top(&self, key: &str, n: usize) -> Result<Vec<(String, i64)>, CacheError> {
        let mut sets = self.sorted.sets();
        Ok(ranked(Self::sorted_entry(&mut sets, key))
            .into_iter()
            .take(n)
            .collect())
    }

    pub(crate) fn sorted_rank(&self, key: &str, member: &str) -> Result<Option<usize>, CacheError> {
        let mut sets = self.sorted.sets();
        let ranked = ranked(Self::sorted_entry(&mut sets, key));
        Ok(ranked.iter().position(|(candidate, _)| candidate == member))
    }

    pub(crate) fn sorted_score(&self, key: &str, member: &str) -> Result<Option<i64>, CacheError> {
        let mut sets = self.sorted.sets();
        Ok(Self::sorted_entry(&mut sets, key)
            .scores
            .get(member)
            .copied())
    }

    pub(crate) fn sorted_remove(&self, key: &str, member: &str) -> Result<bool, CacheError> {
        let mut sets = self.sorted.sets();
        let removed = Self::sorted_entry(&mut sets, key).scores.remove(member);
        if sets.get(key).is_some_and(|data| data.scores.is_empty()) {
            sets.remove(key);
        }
        Ok(removed.is_some())
    }

    pub(crate) fn sorted_expire(&self, key: &str, ttl: Duration) -> Result<bool, CacheError> {
        let mut sets = self.sorted.sets();
        let data = Self::sorted_entry(&mut sets, key);
        if data.scores.is_empty() {
            return Ok(false);
        }
        data.deadline = Instant::now().checked_add(ttl);
        Ok(true)
    }

    pub(crate) fn sorted_clear(&self, key: &str) -> Result<(), CacheError> {
        self.sorted.sets().remove(key);
        Ok(())
    }
}

/// 分数从高到低，同分按成员名升序。
fn ranked(data: &SortedData) -> Vec<(String, i64)> {
    let mut members: Vec<(String, i64)> = data
        .scores
        .iter()
        .map(|(member, score)| (member.clone(), *score))
        .collect();
    members.sort_unstable_by(|(left_member, left_score), (right_member, right_score)| {
        right_score
            .cmp(left_score)
            .then_with(|| left_member.cmp(right_member))
    });
    members
}
