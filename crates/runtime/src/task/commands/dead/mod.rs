//! 死信命令：列出、重放与清除。`--all` 逐页处理，一次运行处理的条数有上界。

mod list;
mod purge;
mod retry;
#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "task-sqlite"))]
pub(super) use purge::preview_purge;
#[cfg(all(test, feature = "task-sqlite"))]
pub(super) use retry::preview_retry;

use crate::task::MAX_DEAD_LETTER_PAGE;
use kxed_core::command::{MAX_PAGE_LIMIT, MAX_RUN_ROWS};

// 命令的页上限就是存储一页的上限，多出来的页存储会拒绝。
const _: () = assert!(MAX_DEAD_LETTER_PAGE == MAX_PAGE_LIMIT);

/// 三条死信命令 `--all` 模式的单次处理行数上限：`list` 与 `retry` 通过返回的 `next` 游标续读，`purge` 直接再次执行即可继续清理剩余项。
const ALL_ROWS: usize = MAX_RUN_ROWS;

fn stopped_note(max_rows: usize) -> String {
    format!("stopped after {max_rows} dead letters; pass the next cursor to --after to continue")
}
