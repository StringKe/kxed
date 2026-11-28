use super::{
    ClaimLimit, StoredTask, StoredTaskType, TaskStoreError, MAX_STORE_CLAIM_BATCH,
    MAX_STORE_DECLARATIONS,
};
use std::time::Duration;

/// 一次领取可能由多轮各自提交的存储操作组成，前几轮写入的租约必须交给调用方执行。
#[derive(Clone, Default)]
pub struct ClaimedTasks {
    pub tasks: Vec<StoredTask>,
    /// 已领到部分租约后打断后续轮次的错误；领取照常返回已领到的部分，调用方据此计数。
    pub interrupted: Option<TaskStoreError>,
    /// 有仍可推进的任务因其他事务持锁被跳过而没有领到；调用方按存储退避重领，不等下一次轮询。
    pub contended: bool,
    /// `ExclusivePolicy::Skip` 的记录领到租约时同键已有记录在执行：不在 `tasks` 里，调用方持其租约结算为 `Cancelled`。
    pub skipped: Vec<StoredTask>,
}

impl ClaimedTasks {
    /// 合并同一次领取里另一段的结果；前段已领到租约时后段的错误记进 `interrupted`，不丢已写入的租约。
    pub fn absorb(
        &mut self,
        part: Result<ClaimedTasks, TaskStoreError>,
    ) -> Result<(), TaskStoreError> {
        match part {
            Ok(part) => {
                self.tasks.extend(part.tasks);
                self.skipped.extend(part.skipped);
                self.contended |= part.contended;
                self.interrupted = self.interrupted.or(part.interrupted);
                Ok(())
            }
            Err(error) if self.tasks.is_empty() && self.skipped.is_empty() => Err(error),
            Err(error) => {
                self.interrupted = self.interrupted.or(Some(error));
                Ok(())
            }
        }
    }
}

/// 单次批量领取请求的参数与跨进程限额约束。
#[derive(Clone)]
pub struct TaskClaim {
    pub owner: [u8; 16],
    pub declarations: Vec<StoredTaskType>,
    pub limit: usize,
    pub lease_for: Duration,
    /// `declarations` 里声明了 `rate` 或 `global_concurrency` 的那些；超限的记录留在队列里，不消耗重试次数。
    pub limits: Vec<ClaimLimit>,
}

impl TaskClaim {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&self.limit)
            || self.declarations.is_empty()
            || self.declarations.len() > MAX_STORE_DECLARATIONS
            || self
                .declarations
                .iter()
                .any(|declaration| !declaration.is_valid())
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        for limit in &self.limits {
            limit.validate()?;
        }
        lease_ms(self.lease_for).map(drop)
    }
}

/// `claim` 与 `renew` 的租期规则：1ms..=24h，按毫秒取整；自定义 `TaskStore` 用它保持与内置后端一致。
pub fn lease_ms(duration: Duration) -> Result<i64, TaskStoreError> {
    let millis = i64::try_from(duration.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)?;
    if !(1..=86_400_000).contains(&millis) {
        return Err(TaskStoreError::InvalidRecord);
    }
    Ok(millis)
}
