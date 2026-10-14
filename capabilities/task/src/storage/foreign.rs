use super::StoredTaskType;
use crate::{TaskId, TaskStatus};

/// `TaskStore::foreign_format_records` 一次至多返回的条数；批量取消按页重复调用，取消后的记录不再出现。
pub const MAX_FOREIGN_FORMAT_PAGE: usize = 512;

/// 未结束而输入首字节是本版本读不懂的信封格式的记录：写入它的 binary 已被替换时没有进程会执行它。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignFormatRecord {
    pub id: TaskId,
    pub task_type: StoredTaskType,
    pub status: TaskStatus,
    /// 记录的信封格式号，即输入的第一个字节。
    pub format: u8,
}
