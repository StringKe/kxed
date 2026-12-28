use super::order_tree::OrderTree;
use super::{MEMBER_OVERHEAD, SortedData, SortedState};
use crate::cache::CacheError;
use crate::cache::local::LocalBackend;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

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

    pub(crate) fn sorted_len(&self, key: &str) -> Result<u64, CacheError> {
        Ok(self
            .sorted
            .state()
            .get_live(key)
            .map_or(0, |data| data.scores.len() as u64))
    }

    pub(crate) fn sorted_range(
        &self,
        key: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<(String, i64)>, CacheError> {
        let mut state = self.sorted.state();
        let Some(data) = state.get_live(key) else {
            return Ok(Vec::new());
        };
        Ok(data.ordered.range(offset, limit))
    }

    pub(crate) fn sorted_add_many(
        &self,
        key: &str,
        entries: &[(String, i64)],
    ) -> Result<(), CacheError> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut dedup: HashMap<&str, i64> = HashMap::with_capacity(entries.len());
        for (member, score) in entries {
            dedup.insert(member.as_str(), *score);
        }

        let mut state = self.sorted.state();
        state.purge_if_expired(key);

        let calc_extra = |state: &SortedState| -> u64 {
            let existing = state.sets.get(key);
            let mut extra = if existing.is_none() {
                key.len() as u64
            } else {
                0
            };
            for member in dedup.keys() {
                if existing.is_none_or(|data| !data.scores.contains_key(*member)) {
                    extra = extra.saturating_add(member.len() as u64 + MEMBER_OVERHEAD);
                }
            }
            extra
        };

        let mut extra = calc_extra(&state);
        if state.total_bytes.saturating_add(extra) > self.max_bytes {
            state.purge_all_expired();
            extra = calc_extra(&state);
            if state.total_bytes.saturating_add(extra) > self.max_bytes {
                return Err(CacheError::ValueTooLarge);
            }
        }

        if !state.sets.contains_key(key) {
            state.total_bytes += key.len() as u64;
            state.sets.insert(key.to_owned(), SortedData::default());
        }
        let mut added_bytes = 0u64;
        let data = state.sets.get_mut(key).expect("key was just inserted");
        for (member, score) in dedup {
            if let Some(slot) = data.scores.get_mut(member) {
                let old = *slot;
                if old != score {
                    *slot = score;
                    let (_, name) = data
                        .ordered
                        .remove(old, member)
                        .expect("existing member missing from order tree");
                    data.ordered.insert((Reverse(score), name));
                }
            } else {
                let delta = member.len() as u64 + MEMBER_OVERHEAD;
                let name: Arc<str> = Arc::from(member);
                data.scores.insert(name.clone(), score);
                data.ordered.insert((Reverse(score), name));
                data.members_bytes += delta;
                added_bytes += delta;
            }
        }
        state.total_bytes += added_bytes;
        Ok(())
    }

    pub(crate) fn sorted_replace_all(
        &self,
        key: &str,
        entries: &[(String, i64)],
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        let mut state = self.sorted.state();
        state.purge_if_expired(key);
        if entries.is_empty() {
            state.remove_set(key);
            return Ok(());
        }

        let mut dedup: HashMap<&str, i64> = HashMap::with_capacity(entries.len());
        for (member, score) in entries {
            dedup.insert(member.as_str(), *score);
        }
        let mut new_members_bytes = 0u64;
        for member in dedup.keys() {
            new_members_bytes =
                new_members_bytes.saturating_add(member.len() as u64 + MEMBER_OVERHEAD);
        }
        let new_set_bytes = (key.len() as u64).saturating_add(new_members_bytes);

        let fits = |state: &SortedState| -> bool {
            let old_set_bytes = state
                .sets
                .get(key)
                .map_or(0, |data| key.len() as u64 + data.members_bytes);
            state
                .total_bytes
                .saturating_sub(old_set_bytes)
                .saturating_add(new_set_bytes)
                <= self.max_bytes
        };

        if !fits(&state) {
            state.purge_all_expired();
            if !fits(&state) {
                return Err(CacheError::ValueTooLarge);
            }
        }

        let mut next = SortedData {
            scores: HashMap::with_capacity(dedup.len()),
            ordered: OrderTree::default(),
            members_bytes: new_members_bytes,
            deadline: ttl.and_then(|d| Instant::now().checked_add(d)),
        };
        for (member, score) in dedup {
            let name: Arc<str> = Arc::from(member);
            next.scores.insert(name.clone(), score);
            next.ordered.insert((Reverse(score), name));
        }

        state.remove_set(key);
        state.total_bytes += new_set_bytes;
        if next.deadline.is_some() {
            state.with_deadline += 1;
        }
        state.sets.insert(key.to_owned(), next);
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    pub(crate) fn sorted_around(
        &self,
        key: &str,
        member: &str,
        radius: usize,
    ) -> Result<Option<Vec<(u64, String, i64)>>, CacheError> {
        let mut state = self.sorted.state();
        let Some(data) = state.get_live(key) else {
            return Ok(None);
        };
        let Some(rank) = data.rank(member) else {
            return Ok(None);
        };
        let start = rank.saturating_sub(radius);
        let end_inclusive = rank.saturating_add(radius);
        let limit = end_inclusive.saturating_sub(start).saturating_add(1);
        let items = data.ordered.range(start, limit);
        Ok(Some(
            items
                .into_iter()
                .enumerate()
                .map(|(i, (m, s))| ((start + i + 1) as u64, m, s))
                .collect(),
        ))
    }
}
