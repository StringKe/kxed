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
}

impl TaskStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::DeadlineExceeded | Self::Lost
        )
    }
}
