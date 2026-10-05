#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TaskStatus {
    Scheduled,
    Queued,
    Running,
    Mapping,
    WaitingChildren,
    Reducing,
    Succeeded,
    Failed,
    Cancelled,
    DeadlineExceeded,
    Lost,
    /// 声明了 `dead_letter` 的持久 Task 最终失败或丢失后进入死信，结果与 `Failed` 相同，
    /// 按 `dead_letter_retention` 保留，可经 `TaskService::requeue_dead` 重投。
    Dead,
}

impl TaskStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded
                | Self::Failed
                | Self::Cancelled
                | Self::DeadlineExceeded
                | Self::Lost
                | Self::Dead
        )
    }
}
