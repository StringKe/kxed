use crate::TaskStatus;

/// 存储里未结束记录按 (key, name, version) 的计数。启动时与本进程的声明及别名比对，
/// 改名或删除声明后遗留的记录不会再被任何进程领取，计数让它们在启动日志与 metrics 里可见。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameCount {
    pub key: u64,
    pub name: String,
    pub version: u32,
    pub pending: u64,
}

/// 仍在保留期内的死信按 (key, name, version) 的计数，只含条数大于 0 的组。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadCount {
    pub key: u64,
    pub name: String,
    pub version: u32,
    pub dead: u64,
}

/// 未结束记录按 (key, name, version, 状态) 的计数，只含条数大于 0 的组；`status` 只取未结束的六种状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusCount {
    pub key: u64,
    pub name: String,
    pub version: u32,
    pub status: TaskStatus,
    pub records: u64,
}
