//! 死信命令：列出、重放与清除。`--all` 逐页处理，一次运行留在内存里的行数有上界。

mod list;
mod purge;
mod retry;
#[cfg(test)]
mod tests;

use crate::MAX_DEAD_LETTER_PAGE;

// `--limit` 的范围写的是字面量，与存储的页上限对齐。
const _: () = assert!(MAX_DEAD_LETTER_PAGE == 256);

/// `list --all` 与 `retry --all` 一次运行至多处理这么多条：结果在渲染前整张留在内存，剩下的按 `next` 游标接着跑。
const ALL_ROWS: usize = 10_000;

fn stopped_note(max_rows: usize) -> String {
    format!("stopped after {max_rows} dead letters; pass the next cursor to --after to continue")
}
