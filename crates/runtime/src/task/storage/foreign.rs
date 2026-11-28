use super::StoredTaskType;
use crate::task::{TaskId, TaskStatus};

/// `TaskStore::foreign_format_records` 单页返回条数上限；批量取消按页重复调用，已取消的记录从后续页排除。
pub const MAX_FOREIGN_FORMAT_PAGE: usize = 512;

/// 未结束且输入首字节不在当前可读信封格式集合内的任务记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignFormatRecord {
    pub id: TaskId,
    pub task_type: StoredTaskType,
    pub status: TaskStatus,
    /// 记录的信封格式号，即输入的第一个字节。
    pub format: u8,
}
