use super::super::TaskStoreError;
use crate::task::TaskStatus;

pub(super) fn status(code: u8) -> Result<TaskStatus, TaskStoreError> {
    match code {
        0 => Ok(TaskStatus::Scheduled),
        1 => Ok(TaskStatus::Queued),
        2 => Ok(TaskStatus::Running),
        3 => Ok(TaskStatus::Mapping),
        4 => Ok(TaskStatus::WaitingChildren),
        5 => Ok(TaskStatus::Reducing),
        6 => Ok(TaskStatus::Succeeded),
        7 => Ok(TaskStatus::Failed),
        8 => Ok(TaskStatus::Cancelled),
        9 => Ok(TaskStatus::DeadlineExceeded),
        10 => Ok(TaskStatus::Lost),
        11 => Ok(TaskStatus::Dead),
        _ => Err(TaskStoreError::CorruptRecord),
    }
}

pub(super) fn code(status: TaskStatus) -> u8 {
    match status {
        TaskStatus::Scheduled => 0,
        TaskStatus::Queued => 1,
        TaskStatus::Running => 2,
        TaskStatus::Mapping => 3,
        TaskStatus::WaitingChildren => 4,
        TaskStatus::Reducing => 5,
        TaskStatus::Succeeded => 6,
        TaskStatus::Failed => 7,
        TaskStatus::Cancelled => 8,
        TaskStatus::DeadlineExceeded => 9,
        TaskStatus::Lost => 10,
        TaskStatus::Dead => 11,
    }
}
