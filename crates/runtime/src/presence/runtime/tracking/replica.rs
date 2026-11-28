use super::table::{Changes, Table};
use crate::fabric::NodeId;
use crate::presence::tracking::{Tracked, MAX_TRACKED_PRESENCES};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// 失去同步后缓冲的增量变更上限，满了丢最旧的：快照总是新于请求时刻，最旧的变更最可能已在快照里。
const MAX_BUFFERED_UPDATES: usize = 4096;
/// 没有收到完整快照时重新请求的间隔。
pub(crate) const REQUEST_RETRY: Duration = Duration::from_secs(2);

pub(crate) enum Update {
    Track(u64, Tracked),
    Untrack(u64, String, u64),
}

impl Update {
    fn version(&self) -> u64 {
        match self {
            Self::Track(version, _) | Self::Untrack(version, ..) => *version,
        }
    }
}

struct Pending {
    version: u64,
    expected: u64,
    items: Vec<Tracked>,
}

/// 本机对某个远端进程这一代跟踪表的同步进度。没收到过任何帧的进程按序号 0、空表、已同步处理。
pub(crate) struct Replica {
    pub(crate) generation: u64,
    pub(crate) version: u64,
    pub(crate) synced: bool,
    pending: Option<Pending>,
    buffered: VecDeque<Update>,
    requested_at: Option<Instant>,
}

impl Replica {
    pub(crate) fn new(generation: u64) -> Self {
        Self {
            generation,
            version: 0,
            synced: true,
            pending: None,
            buffered: VecDeque::new(),
            requested_at: None,
        }
    }

    /// 已同步时只接纳紧接着的下一个序号；更早的是重复帧，更晚的说明中间有漏投，转入缓冲并等待快照。
    pub(crate) fn update(
        &mut self,
        table: &mut Table,
        node: NodeId,
        update: Update,
        changes: &mut Changes,
    ) {
        if self.synced {
            let version = update.version();
            if version <= self.version {
                return;
            }
            if version == self.version + 1 {
                self.apply(table, node, update, changes);
                return;
            }
            self.synced = false;
        }
        if self.buffered.len() >= MAX_BUFFERED_UPDATES {
            self.buffered.pop_front();
        }
        self.buffered.push_back(update);
    }

    pub(crate) fn digest(&mut self, version: u64) {
        if self.synced && version > self.version {
            self.synced = false;
        }
    }

    pub(crate) fn begin(&mut self, version: u64, count: u64) {
        self.pending = Some(Pending {
            version,
            expected: count,
            items: Vec::new(),
        });
    }

    pub(crate) fn entries(&mut self, version: u64, items: Vec<Tracked>) {
        let fits = self.pending.as_ref().is_some_and(|pending| {
            pending.version == version
                && pending.items.len() + items.len() <= pending.expected as usize
        });
        match self.pending.as_mut() {
            Some(pending) if fits => pending.items.extend(items),
            _ => self.pending = None,
        }
    }

    /// 完整快照替换该进程名下的条目，再按序重放缓冲里更新的变更；重放遇到缺口时保持未同步，等下一次请求。
    pub(crate) fn end(
        &mut self,
        table: &mut Table,
        node: NodeId,
        version: u64,
        count: u64,
        changes: &mut Changes,
    ) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let complete = pending.version == version
            && pending.expected == count
            && pending.items.len() as u64 == count;
        if !complete || (self.synced && version <= self.version) {
            return;
        }
        table.replace_node(node, self.generation, pending.items, changes);
        self.version = version;
        self.synced = true;
        self.requested_at = None;
        for update in std::mem::take(&mut self.buffered) {
            let next = update.version();
            if next <= self.version {
                continue;
            }
            if next != self.version + 1 {
                self.synced = false;
                return;
            }
            self.apply(table, node, update, changes);
            if !self.synced {
                return;
            }
        }
    }

    /// 未同步且距上次请求已过 `REQUEST_RETRY` 时返回 true 并记下这次请求。
    pub(crate) fn wants_snapshot(&mut self, now: Instant) -> bool {
        if self.synced {
            return false;
        }
        let due = self
            .requested_at
            .is_none_or(|at| now.saturating_duration_since(at) >= REQUEST_RETRY);
        if due {
            self.requested_at = Some(now);
        }
        due
    }

    /// 对端超出条目上限说明它与本机配置不一致，不写入并转为未同步，副本停在已知状态。
    fn apply(&mut self, table: &mut Table, node: NodeId, update: Update, changes: &mut Changes) {
        match update {
            Update::Track(version, item) => {
                let full = !table.holds(node, &item.topic, item.conn)
                    && table.owned_len(node) >= MAX_TRACKED_PRESENCES;
                if full {
                    self.synced = false;
                    return;
                }
                table.upsert(node, self.generation, item, changes);
                self.version = version;
            }
            Update::Untrack(version, topic, conn) => {
                table.remove(node, &topic, conn, changes);
                self.version = version;
            }
        }
    }
}
