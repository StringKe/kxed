use std::fmt::{Display, Formatter};

/// serde 与 `Display` 都写成 snake_case（`waiting_children`），HTTP 响应直接放进 JSON；存储用整数码，不受文本形式影响。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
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

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Mapping => "mapping",
            Self::WaitingChildren => "waiting_children",
            Self::Reducing => "reducing",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::DeadlineExceeded => "deadline_exceeded",
            Self::Lost => "lost",
            Self::Dead => "dead",
        }
    }
}

impl Display for TaskStatus {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::TaskStatus;

    #[test]
    fn serde_and_display_use_the_same_snake_case_name() {
        for status in [
            TaskStatus::Scheduled,
            TaskStatus::Queued,
            TaskStatus::Running,
            TaskStatus::Mapping,
            TaskStatus::WaitingChildren,
            TaskStatus::Reducing,
            TaskStatus::Succeeded,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
            TaskStatus::DeadlineExceeded,
            TaskStatus::Lost,
            TaskStatus::Dead,
        ] {
            let json = serde_json::to_value(status).unwrap();
            assert_eq!(json, serde_json::Value::String(status.to_string()));
            assert_eq!(serde_json::from_value::<TaskStatus>(json).unwrap(), status);
        }
    }
}
