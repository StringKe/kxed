/// 持久模式下游标落后于存储时钟时怎样处理积压的 occurrence；由同一存储上的全部进程按计划模板执行。
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum CronMisfire {
    /// 逐个补跑全部积压，每条计划每轮至多推进 `cron_catch_up_limit` 个，直到追上当前时刻。
    #[default]
    CatchUp,
    /// 积压合并成一次：只触发不晚于当前时刻的最后一个 occurrence，更早的跳过。
    Latest,
    /// 积压全部跳过：最后一个到期 occurrence 落后不超过 `tasks.cron.misfire_grace` 时照常触发，否则也跳过，等下一个 occurrence。
    Skip,
}

/// 同一计划的上一次 occurrence 还没有结束时，下一次到期的 occurrence 怎样处理；持久模式下跨进程生效。
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum CronOverlap {
    /// 不检查上一次，到期即触发。
    #[default]
    Allow,
    /// 上一次未结束时跳过这期间到期的 occurrence，游标前移。
    Skip,
    /// 上一次未结束时游标停住，结束后再按 [`CronMisfire`] 处理积压。
    Queue,
}

impl CronMisfire {
    pub(crate) fn wire(self) -> u8 {
        match self {
            Self::CatchUp => 0,
            Self::Latest => 1,
            Self::Skip => 2,
        }
    }

    pub(crate) fn from_wire(value: u8) -> Option<Self> {
        [Self::CatchUp, Self::Latest, Self::Skip]
            .into_iter()
            .find(|policy| policy.wire() == value)
    }
}

impl CronOverlap {
    pub(crate) fn wire(self) -> u8 {
        match self {
            Self::Allow => 0,
            Self::Skip => 1,
            Self::Queue => 2,
        }
    }

    pub(crate) fn from_wire(value: u8) -> Option<Self> {
        [Self::Allow, Self::Skip, Self::Queue]
            .into_iter()
            .find(|policy| policy.wire() == value)
    }
}
