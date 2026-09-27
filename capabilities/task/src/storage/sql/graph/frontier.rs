use super::links::{ChildLink, GraphKey, TaskKey};
use super::summaries::{ChildSummary, ChildTask};
use super::{SqlTaskStore, TaskStoreError};
use crate::storage::sql::FORMAT;
use sea_orm::ConnectionTrait;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 一张图还没找到未结束 child 时每轮读取的链接数；找到后只再读到顺序窗口末尾。
const PAGE: u32 = 128;
/// 超出时整体清空，丢失的只是下一次读取的起点。
const MAX_PREFIXES: usize = 4096;

/// 每张图已确认全部结束的 ordinal 前缀长度。child 终态不可逆，任何时刻读到的值都是真实前缀的下界，
/// 因此各进程各自记录也不需要与其他进程同步；领取从这里开始读，已结束的 child 只在越过它的那次领取中读一次。
#[derive(Clone, Default)]
pub(in crate::storage::sql) struct SettledPrefixes(Arc<Mutex<HashMap<GraphKey, u32>>>);

impl SettledPrefixes {
    fn get(&self, root: &GraphKey) -> u32 {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(root)
            .copied()
            .unwrap_or(0)
    }

    fn advance(&self, root: GraphKey, settled: u32) {
        let mut prefixes = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if prefixes.len() >= MAX_PREFIXES && !prefixes.contains_key(&root) {
            prefixes.clear();
        }
        let prefix = prefixes.entry(root).or_default();
        *prefix = (*prefix).max(settled);
    }
}

/// 领取所需的 child 统计：第一个未结束的 ordinal 与持有有效租约的 child 数。
#[derive(Default)]
pub(in crate::storage::sql) struct Frontier {
    pub first_pending: Option<u32>,
    pub active: u32,
    invalid: bool,
    /// 连续读到的最后一个 ordinal 之后的位置。
    end: u32,
    /// 读到的链接少于请求的范围，说明已到链接末尾。
    exhausted: bool,
}

impl Frontier {
    /// 已锁 root 时 emitted 不再变化：读到的范围内任何缺失、越界或格式不符的 child 都是损坏。
    pub fn verify(&self, emitted: u32) -> Result<(), TaskStoreError> {
        if self.invalid || self.end > emitted || (self.exhausted && self.end != emitted) {
            return Err(TaskStoreError::CorruptRecord);
        }
        Ok(())
    }
}

struct Scan {
    next: u32,
    window: u32,
    frontier: Frontier,
}

impl Scan {
    /// 租约只发给 `first_pending + window` 之前的 child，且 first_pending 只增不减，
    /// 所以持有租约的 child 都在第一个未结束 child 之后的一个顺序窗口内。
    fn until(&self) -> u32 {
        match self.frontier.first_pending {
            Some(first) => first.saturating_add(self.window),
            None => self.next.saturating_add(self.window.max(PAGE)),
        }
    }

    fn finished(&self) -> bool {
        self.frontier.exhausted
            || self
                .frontier
                .first_pending
                .is_some_and(|first| self.next >= first.saturating_add(self.window))
    }

    fn read(&mut self, page: &[&ChildLink], tasks: &HashMap<TaskKey, ChildTask>, until: u32) {
        let frontier = &mut self.frontier;
        let mut expected = self.next;
        for link in page {
            let Ok(ordinal) = u32::try_from(link.ordinal) else {
                frontier.invalid = true;
                continue;
            };
            frontier.invalid |= ordinal != expected;
            expected = ordinal.saturating_add(1);
            let task = tasks
                .get(&link.task)
                .filter(|task| task.format == FORMAT && link.format == FORMAT);
            let Some(task) = task else {
                frontier.invalid = true;
                continue;
            };
            match task.state {
                0..=5 => {
                    if frontier.first_pending.is_none() {
                        frontier.first_pending = Some(ordinal);
                    }
                    frontier.active += u32::from(task.leased);
                }
                6..=10 => {}
                _ => frontier.invalid = true,
            }
        }
        self.close(expected, until);
    }

    /// 聚合结果只有条数与首尾 ordinal；三者对不上 `[next, next + total)` 即有缺失或越界。
    fn absorb(&mut self, summary: Option<&ChildSummary>, until: u32) {
        let mut expected = self.next;
        if let Some(summary) = summary {
            let total = i64::try_from(summary.total).unwrap_or(i64::MAX);
            let first = i64::from(self.next);
            let frontier = &mut self.frontier;
            frontier.invalid |= summary.invalid
                || summary.first_ordinal != Some(first)
                || summary.last_ordinal != Some(first + total - 1);
            frontier.first_pending = frontier.first_pending.or(summary.first_pending);
            frontier.active += summary.active;
            expected = u32::try_from(first + total).unwrap_or(u32::MAX);
        }
        self.close(expected, until);
    }

    fn close(&mut self, expected: u32, until: u32) {
        self.frontier.end = expected;
        self.frontier.exhausted = expected < until || until <= self.next;
        self.next = until;
    }

    fn settled(&self) -> Option<u32> {
        if self.frontier.invalid {
            return None;
        }
        Some(self.frontier.first_pending.unwrap_or(self.frontier.end))
    }
}

impl SqlTaskStore {
    /// `windows` 为每张图的顺序窗口。读取从已知的结束前缀开始，到第一个未结束 child 之后一个窗口为止，
    /// 读取量与图的 child 总数无关；整图统计只留给进度、reduce 与结算。
    pub(in crate::storage::sql) async fn child_frontiers<C: ConnectionTrait>(
        &self,
        connection: &C,
        windows: &[(GraphKey, u32)],
    ) -> Result<HashMap<GraphKey, Frontier>, TaskStoreError> {
        let mut scans = windows
            .iter()
            .map(|&(root, window)| {
                let next = self.settled_prefixes.get(&root);
                let frontier = Frontier {
                    end: next,
                    ..Frontier::default()
                };
                (
                    root,
                    Scan {
                        next,
                        window,
                        frontier,
                    },
                )
            })
            .collect::<HashMap<_, _>>();
        let mut frontiers = HashMap::with_capacity(scans.len());
        while !scans.is_empty() {
            let ranges = scans
                .iter()
                .map(|(root, scan)| (*root, scan.next, scan.until()))
                .collect::<Vec<_>>();
            let page = self.frontier_page(connection, &ranges).await?;
            for (root, _, until) in ranges {
                let Some(mut scan) = scans.remove(&root) else {
                    continue;
                };
                match &page {
                    Page::Aggregated(summaries) => scan.absorb(summaries.get(&root), until),
                    Page::Rows(links, tasks) => {
                        let mut rows = links
                            .iter()
                            .filter(|link| link.root == root)
                            .collect::<Vec<_>>();
                        rows.sort_by_key(|link| link.ordinal);
                        scan.read(&rows, tasks, until);
                    }
                }
                if !scan.finished() {
                    scans.insert(root, scan);
                    continue;
                }
                if let Some(settled) = scan.settled() {
                    self.settled_prefixes.advance(root, settled);
                }
                frontiers.insert(root, scan.frontier);
            }
        }
        Ok(frontiers)
    }

    /// 能在一条语句里连接聚合的后端逐段返回每张图一行，不把链接与任务逐行传回进程；
    /// PostgreSQL 的连接计划依赖 namespace 统计，仍分两条单表读取后在进程内配对。
    async fn frontier_page<C: ConnectionTrait>(
        &self,
        connection: &C,
        ranges: &[(GraphKey, u32, u32)],
    ) -> Result<Page, TaskStoreError> {
        if self.driver.aggregates_child_stats() {
            let summaries = self
                .aggregate_children(connection, self.child_ranges(ranges))
                .await?;
            return Ok(Page::Aggregated(summaries));
        }
        let links = self.links_in_ranges(connection, ranges).await?;
        let tasks = self.child_tasks(connection, &links).await?;
        Ok(Page::Rows(links, tasks))
    }
}

enum Page {
    Aggregated(HashMap<GraphKey, ChildSummary>),
    Rows(Vec<ChildLink>, HashMap<TaskKey, ChildTask>),
}
