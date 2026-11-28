//! 公开站点的限额。每档是一个滑动窗口，键的数量有上限，状态只在进程内存里，重启即丢。

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// 一个来源在窗口内至多 `max` 次；键满了先清掉窗口已空的键，仍满则拒绝新键，不挤掉别人的计数。
pub struct Limiter<K> {
    max: usize,
    span: Duration,
    capacity: usize,
    hits: Mutex<HashMap<K, VecDeque<Instant>>>,
}

impl<K: Hash + Eq + Clone> Limiter<K> {
    pub fn new(max: usize, span: Duration, capacity: usize) -> Self {
        Self {
            max,
            span,
            capacity,
            hits: Mutex::new(HashMap::new()),
        }
    }

    /// 读一次判定但不记：先判页面档，全站档拒绝时页面档不被消耗；两档都放行才用 [`Limiter::record`] 一起记。
    pub fn check(&self, key: &K, now: Instant) -> Result<(), Duration> {
        let hits = self.hits.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(queue) = hits.get(key) else {
            if hits.len() < self.capacity || self.has_expired(&hits, now) {
                return Ok(());
            }
            return Err(self.span);
        };
        let fresh = queue
            .iter()
            .filter(|hit| now.saturating_duration_since(**hit) < self.span)
            .count();
        if fresh < self.max {
            return Ok(());
        }
        let oldest = queue.front().copied().unwrap_or(now);
        Err(self
            .span
            .saturating_sub(now.saturating_duration_since(oldest)))
    }

    fn has_expired(&self, hits: &HashMap<K, VecDeque<Instant>>, now: Instant) -> bool {
        let span = self.span;
        hits.values().any(|queue| {
            queue
                .back()
                .is_some_and(|last| now.saturating_duration_since(*last) >= span)
        })
    }

    pub fn record(&self, key: &K, now: Instant) {
        let mut hits = self.hits.lock().unwrap_or_else(PoisonError::into_inner);
        if !hits.contains_key(key) && hits.len() >= self.capacity {
            let span = self.span;
            hits.retain(|_, queue| {
                queue
                    .back()
                    .is_some_and(|last| now.saturating_duration_since(*last) < span)
            });
            if hits.len() >= self.capacity {
                return;
            }
        }
        let queue = hits.entry(key.clone()).or_default();
        while queue
            .front()
            .is_some_and(|first| now.saturating_duration_since(*first) >= self.span)
        {
            queue.pop_front();
        }
        queue.push_back(now);
    }

    /// 记一次；超限时给出还要等多久才能再来。
    pub fn admit(&self, key: &K, now: Instant) -> Result<(), Duration> {
        self.check(key, now)?;
        self.record(key, now);
        Ok(())
    }
}

/// 页面实例的编号：一个标签页里的一个文档页就是一个「会话」，Livecell 的事件拿不到 cookie 与来源地址。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PageKey(pub u64);

/// 被拒绝时给读者看的话：说明是哪一档、还要等多久。
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Page(Duration),
    Site(Duration),
}

impl Refusal {
    pub fn message(&self) -> String {
        match self {
            Self::Page(wait) => format!("这个页面提交得太频繁，请 {} 秒后再试。", seconds(*wait)),
            Self::Site(wait) => format!(
                "演示正忙，全站每分钟的名额已用完，请 {} 秒后再试。",
                seconds(*wait)
            ),
        }
    }
}

fn seconds(wait: Duration) -> u64 {
    wait.as_secs() + 1
}

/// 每个演示动作有「每页」与「全站」两档。按来源 IP 的一档由 `config/security.toml` 对 `POST /_livecell` 的路由限流承担。
pub struct Budget {
    page: Limiter<PageKey>,
    site: Limiter<()>,
}

impl Budget {
    pub fn new(page_per_minute: usize, site_per_minute: usize) -> Self {
        let minute = Duration::from_secs(60);
        Self {
            page: Limiter::new(page_per_minute, minute, PAGE_KEYS),
            site: Limiter::new(site_per_minute, minute, 1),
        }
    }

    pub fn admit(&self, page: PageKey) -> Result<(), Refusal> {
        self.admit_at(page, Instant::now())
    }

    /// 页面档只查不记，全站档放行后才记页面档：全站已满时页面的额度不被消耗，提示也指向真正拒绝的那一档。
    fn admit_at(&self, page: PageKey, now: Instant) -> Result<(), Refusal> {
        self.page.check(&page, now).map_err(Refusal::Page)?;
        self.site.admit(&(), now).map_err(Refusal::Site)?;
        self.page.record(&page, now);
        Ok(())
    }
}

/// 同时记录的页面数与来源数上限：满了以后新键要等旧键的窗口过去。
pub(super) const PAGE_KEYS: usize = 4096;

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn a_source_gets_its_quota_per_window_and_the_wait_shrinks_as_time_passes() {
        let start = Instant::now();
        let limiter = Limiter::new(3, Duration::from_secs(60), 8);
        for second in [0, 1, 2] {
            assert!(limiter.admit(&"a", at(start, second)).is_ok());
        }
        assert_eq!(
            limiter.admit(&"a", at(start, 10)),
            Err(Duration::from_secs(50))
        );
        assert!(
            limiter.admit(&"b", at(start, 10)).is_ok(),
            "another source is unaffected"
        );
        assert!(
            limiter.admit(&"a", at(start, 60)).is_ok(),
            "the oldest hit left the window"
        );
    }

    #[test]
    fn a_full_key_table_refuses_new_keys_without_evicting_live_counts() {
        let start = Instant::now();
        let limiter = Limiter::new(1, Duration::from_secs(60), 2);
        assert!(limiter.admit(&1, start).is_ok());
        assert!(limiter.admit(&2, start).is_ok());
        assert!(
            limiter.admit(&3, at(start, 1)).is_err(),
            "no room for a third live key"
        );
        assert!(
            limiter.admit(&1, at(start, 1)).is_err(),
            "key 1 still holds its count"
        );
        assert!(
            limiter.admit(&3, at(start, 61)).is_ok(),
            "expired keys make room"
        );
    }

    #[test]
    fn a_budget_reports_which_tier_refused() {
        let start = Instant::now();
        let budget = Budget::new(2, 3);
        assert!(budget.admit_at(PageKey(1), start).is_ok());
        assert!(budget.admit_at(PageKey(1), start).is_ok());
        assert!(matches!(
            budget.admit_at(PageKey(1), start),
            Err(Refusal::Page(_))
        ));
        assert!(budget.admit_at(PageKey(2), start).is_ok());
        assert!(matches!(
            budget.admit_at(PageKey(3), start),
            Err(Refusal::Site(_))
        ));
    }

    /// 全站档拒绝的那次不能记到页面头上，否则窗口过去后这一页的第二次提交会被误判为页面太频繁。
    #[test]
    fn a_site_refusal_leaves_the_page_quota_untouched() {
        let start = Instant::now();
        let budget = Budget::new(2, 2);
        assert!(budget.admit_at(PageKey(1), start).is_ok());
        assert!(budget.admit_at(PageKey(2), start).is_ok());
        assert!(matches!(
            budget.admit_at(PageKey(3), at(start, 10)),
            Err(Refusal::Site(_))
        ));
        assert!(budget.admit_at(PageKey(3), at(start, 60)).is_ok());
        assert!(budget.admit_at(PageKey(3), at(start, 61)).is_ok());
    }
}
