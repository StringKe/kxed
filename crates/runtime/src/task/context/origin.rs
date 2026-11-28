use crate::task::{CronOccurrenceId, InstanceTrigger, TaskId};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TaskOrigin {
    Instance(InstanceTrigger),
    Cron(CronOccurrenceId),
    /// `NormalTask::failed` 的这次运行，带最终失败的那条 Task 的 id。
    Failed(TaskId),
}
