use crate::task::TaskStatus;

/// 当前命名空间内未结束记录按 `(key, name, version)` 分组的待处理计数；启动时与本进程已注册声明比对，在日志与指标中暴露无匹配执行器的积压记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameCount {
    pub key: u64,
    pub name: String,
    pub version: u32,
    pub pending: u64,
}

/// 仍在保留期内的死信按 `(key, name, version)` 分组的计数，仅包含计数大于 0 的分组。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadCount {
    pub key: u64,
    pub name: String,
    pub version: u32,
    pub dead: u64,
}

/// 未结束记录按 `(key, name, version, status)` 分组的计数（仅含计数大于 0 的组，`status` 为六种未结束状态之一）；`due` 为已到期待领取的条数，仅 `Scheduled` 分组可非零。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusCount {
    pub key: u64,
    pub name: String,
    pub version: u32,
    pub status: TaskStatus,
    pub records: u64,
    pub due: u64,
}
