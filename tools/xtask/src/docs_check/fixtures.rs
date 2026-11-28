//! `cargo xtask package` 运行 `tests/repo/fixtures/` 下的每个子目录，README 的 consumer 清单要与之一一对应。

use std::collections::BTreeSet;

pub const README: &str = "tests/repo/README.md";
pub const FIXTURES: &str = "tests/repo/fixtures";
const LINK: &str = "](fixtures/";

pub fn check(source: &str, fixtures: &[String]) -> Vec<String> {
    let listed: BTreeSet<&str> = source
        .split(LINK)
        .skip(1)
        .filter_map(|rest| rest.split(')').next())
        .map(|name| name.trim_end_matches('/'))
        .collect();
    let present: BTreeSet<&str> = fixtures.iter().map(String::as_str).collect();
    let missing = present
        .difference(&listed)
        .map(|name| format!("{README} does not list the fixture consumer {FIXTURES}/{name}"));
    let stale = listed.difference(&present).map(|name| {
        format!("{README} lists fixtures/{name}, which is not a directory under {FIXTURES}")
    });
    missing.chain(stale).collect()
}
