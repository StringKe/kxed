//! 分页类运维命令的同一组约定：`--limit` 缺省 64、上限 256，`--all` 一次运行至多处理 10000 行，
//! 结果有后续时才给出 `next`，空页与空库的文案不同。

/// `--limit` 的缺省值。`#[arg(default = 64, range = 1..=256)]` 只接受字面量，命令用 [`assert_page_limits`] 与这里对齐。
pub const PAGE_LIMIT: usize = 64;

/// `--limit` 的上限，也是存储一页的上限。
pub const MAX_PAGE_LIMIT: usize = 256;

/// `--all` 或一次批量操作在一次运行里至多处理的行数：约束的是一次运行占用存储的时间，剩下的按 `next` 续接。
pub const MAX_RUN_ROWS: usize = 10_000;

/// 在命令的 `#[arg(default = .., range = 1..=..)]` 旁写 `const _: () = assert_page_limits(64, 256);`，字面量偏离约定时编译失败。
pub const fn assert_page_limits(default: usize, max: usize) {
    assert!(default == PAGE_LIMIT && max == MAX_PAGE_LIMIT);
}

/// 多取一条读出的行裁成一页：返回这一页与后面是否还有。只有后面还有时才给出 `next`，`next` 因此不指向空页。
pub fn page_of<T>(mut rows: Vec<T>, limit: usize) -> (Vec<T>, bool) {
    let more = rows.len() > limit;
    rows.truncate(limit);
    (rows, more)
}

/// 没有行时的文案：带着游标读到的空页写 `No more <things>.`，从头读到的空表写 `No <things>.`。
pub fn empty_page(things: &str, continued: bool) -> String {
    if continued {
        format!("No more {things}.")
    } else {
        format!("No {things}.")
    }
}

#[cfg(test)]
mod tests {
    use super::{assert_page_limits, empty_page, page_of, MAX_PAGE_LIMIT, PAGE_LIMIT};

    /// 恰好读满一页时后面没有：`more` 为假，命令不给 `next`；多出的那一条只用来判断，不进这一页。
    #[test]
    fn a_page_reports_more_only_when_a_row_beyond_it_was_read() {
        assert_eq!(page_of(vec![1, 2], 2), (vec![1, 2], false));
        assert_eq!(page_of(vec![1, 2, 3], 2), (vec![1, 2], true));
        assert_eq!(page_of(Vec::<u8>::new(), 2), (Vec::new(), false));
        assert_page_limits(PAGE_LIMIT, MAX_PAGE_LIMIT);
    }

    #[test]
    fn an_empty_page_reads_differently_from_an_empty_table() {
        assert_eq!(empty_page("dead letters", false), "No dead letters.");
        assert_eq!(empty_page("dead letters", true), "No more dead letters.");
    }
}
