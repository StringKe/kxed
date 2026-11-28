use crate::task::cron::CronScheduleId;
use std::collections::HashMap;

/// 墓碑状态：`Pending` 表示本机已取消但待全集群确认并在重宣告周期补发扇出，`Passive` 表示取消已收敛并用于拦截低代次重宣告。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TombstoneState {
    Pending,
    Passive,
}

#[derive(Clone, Copy)]
pub(crate) struct Tombstone {
    pub incarnation: u64,
    pub state: TombstoneState,
    /// 标识本轮取消是否实际停止了一条活跃记录，用于向调用方区分首次停用与幂等确认。
    killed_live: bool,
    /// 单调递增的 LRU 访问序号，避免测试时钟冻结时退化为哈希表迭代顺序。
    last_hit: u64,
}

/// 取消墓碑的有界容器，容量与 `cron_schedules` 对齐。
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

    /// 读取墓碑并刷新 LRU 序号，防止仍被集群重宣告引用的取消记录被淘汰。
    pub fn touch(&mut self, id: CronScheduleId) -> Option<Tombstone> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.entries.get_mut(&id)?;
        entry.last_hit = clock;
        Some(*entry)
    }

    /// 仅移除已收敛的 `Passive` 墓碑，保留仍在等待后台扇出确认的 `Pending` 条目。
    pub fn remove_settled(&mut self, id: CronScheduleId) {
        if self
            .entries
            .get(&id)
            .is_some_and(|entry| entry.state == TombstoneState::Passive)
        {
            self.entries.remove(&id);
        }
    }

    /// 写入或抬升墓碑代次（低代次请求不覆盖高代次记录），返回被容量淘汰条目的状态供指标统计。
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

    /// 将匹配 `incarnation` 的墓碑由 `Pending` 置为 `Passive` 并返回 `killed_live`；代次不符或已收敛时返回 `None`。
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

    /// 按 LRU 升序取出至多 `limit` 条待补发扇出的 `Pending` 墓碑。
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

    /// 容量满时优先淘汰最久未命中的 `Passive` 墓碑，尽量保留尚未完成集群收敛的 `Pending` 条目。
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
