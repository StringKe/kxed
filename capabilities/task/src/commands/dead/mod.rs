//! 死信命令：列出、重放与清除。`--all` 逐页处理，一次运行处理的条数有上界。

mod list;
mod purge;
mod retry;
#[cfg(test)]
mod tests;

use crate::MAX_DEAD_LETTER_PAGE;
use kxed_core::command::{MAX_PAGE_LIMIT, MAX_RUN_ROWS};

// 命令的页上限就是存储一页的上限，多出来的页存储会拒绝。
const _: () = assert!(MAX_DEAD_LETTER_PAGE == MAX_PAGE_LIMIT);

/// 三条命令的 `--all` 一次运行至多处理这么多条。`list` 与 `retry` 的结果在渲染前整张留在内存，剩下的按 `next` 游标接着跑；
/// `purge` 清掉的不再列出，重跑同一条命令就是续接。
const ALL_ROWS: usize = MAX_RUN_ROWS;

fn stopped_note(max_rows: usize) -> String {
    format!("stopped after {max_rows} dead letters; pass the next cursor to --after to continue")
}
