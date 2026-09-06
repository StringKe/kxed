use crate::cron::CronScheduleId;
use std::collections::HashMap;

/// tombstone 的两种状态。`Pending` 表示本机已经取消但还没确认全集群收敛，
/// 每个重宣告周期重跑一轮扇出；`Passive` 表示取消已经 settle，只剩下挡住
/// 旧代次重宣告这一个作用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TombstoneState {
    Pending,
    Passive,
}

#[derive(Clone, Copy)]
pub(crate) struct Tombstone {
    pub incarnation: u64,
    pub state: TombstoneState,
    /// 这一轮取消是不是真的把一条还活着的 record 停了下来。业务调用要据它
    /// 区分「这次调用停掉了计划」与「计划早就死了，只是顺手确认一遍」。
    killed_live: bool,
    /// LRU 序号。用单调计数器而不是 `Instant`：暂停时钟下多条 tombstone 会拿到
    /// 同一个 `Instant`，淘汰顺序会变成 HashMap 的迭代顺序。
    last_hit: u64,
}

/// 取消记录的有界容器。容量与 `cron_schedules` 同源：tombstone 是 schedule 的
/// 影子，两者同阶才不会让取消记录本身变成一条无界增长的路径。
pub(crate) struct TombstoneStore {
    entries: HashMap<CronScheduleId, Tombstone>,
    capacity: usize,
    clock: u64,
}

impl TombstoneStore {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            capacity: capacity.max(1),
            clock: 0,
        }
    }

    /// 读取并抬高 LRU 位置：重宣告命中一条 tombstone 说明它还在被集群引用，
    /// 此时淘汰它等于让那条已取消的 schedule 复活。
    pub fn touch(&mut self, id: CronScheduleId) -> Option<Tombstone> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.entries.get_mut(&id)?;
        entry.last_hit = clock;
        Some(*entry)
    }

    /// 只丢弃已经 settle 的 tombstone。仍在 `Pending` 的那一轮取消还没确认收敛，
    /// 删掉它等于让后台重试凭空消失，那一轮永远收不齐。
    pub fn remove_settled(&mut self, id: CronScheduleId) {
        if self
            .entries
            .get(&id)
            .is_some_and(|entry| entry.state == TombstoneState::Passive)
        {
            self.entries.remove(&id);
        }
    }

    /// 写入或升级一条 tombstone，返回被淘汰条目的状态供指标记账。
    /// 更低的代次不覆盖更高的代次：迟到的旧取消不能把已知的最新代次改小。
    pub fn put(
        &mut self,
        id: CronScheduleId,
        incarnation: u64,
        state: TombstoneState,
        killed_live: bool,
    ) -> Option<TombstoneState> {
        self.clock += 1;
        let clock = self.clock;
        if let Some(entry) = self.entries.get_mut(&id) {
            if incarnation < entry.incarnation {
                return None;
            }
            entry.last_hit = clock;
            if incarnation > entry.incarnation {
                entry.incarnation = incarnation;
                entry.state = state;
                entry.killed_live = killed_live;
            } else {
                entry.killed_live |= killed_live;
                if state == TombstoneState::Passive {
                    entry.state = TombstoneState::Passive;
                }
            }
            return None;
        }
        let evicted = self.evict_one();
        self.entries.insert(
            id,
            Tombstone {
                incarnation,
                state,
                killed_live,
                last_hit: clock,
            },
        );
        evicted
    }

    /// `Pending -> Passive`。`Some` 表示这次调用完成了迁移，携带这一轮是否真的
    /// 停掉过一条活 record；更高代次的 tombstone 说明这条 id 已经被重建又取消
    /// 过，旧轮次的 settle 不再有意义。
    pub fn settle(&mut self, id: CronScheduleId, incarnation: u64) -> Option<bool> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.entries.get_mut(&id)?;
        if entry.incarnation != incarnation || entry.state == TombstoneState::Passive {
            return None;
        }
        entry.state = TombstoneState::Passive;
        entry.last_hit = clock;
        Some(entry.killed_live)
    }

    /// 待重跑的取消轮次，按 LRU 顺序取最旧的若干条：先照顾等得最久的那些。
    pub fn pending(&self, limit: usize) -> Vec<(CronScheduleId, u64)> {
        let mut pending = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.state == TombstoneState::Pending)
            .map(|(id, entry)| (entry.last_hit, *id, entry.incarnation))
            .collect::<Vec<_>>();
        pending.sort_unstable();
        pending
            .into_iter()
            .take(limit)
            .map(|(_, id, incarnation)| (id, incarnation))
            .collect()
    }

    /// 先淘汰最久未命中的 passive：它只是防复活的保险，丢掉的代价是一次可能的
    /// 复活；pending 还欠着一轮未完成的扇出，丢掉等于永久失去那次取消的收敛。
    fn evict_one(&mut self) -> Option<TombstoneState> {
        if self.entries.len() < self.capacity {
            return None;
        }
        let victim = self
            .entries
            .iter()
            .map(|(id, entry)| (entry.state == TombstoneState::Pending, entry.last_hit, *id))
            .min()?;
        let evicted = self.entries.remove(&victim.2)?;
        Some(evicted.state)
    }
}
