//! `plugins/README.md` 的 Integration Plugin 与 Livecell 分层两张表是官方 package 的索引，
//! 表行里 `](<目录>/README.md)` 链接到的目录集合要等于 `plugins/` 下带 `Cargo.toml` 的 package 目录集合。

use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const README: &str = "plugins/README.md";
const PLUGINS: &str = "plugins/";
const SECTIONS: &[&str] = &["## Integration Plugin", "## Livecell 分层"];
const LINK: &str = "](";
const TARGET: &str = "/README.md)";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(README) {
        return Ok(Vec::new());
    }
    let packages: Vec<String> = tracked
        .files()
        .filter_map(|path| path.strip_prefix(PLUGINS)?.strip_suffix("/Cargo.toml"))
        .map(str::to_owned)
        .collect();
    Ok(check(&read(root, README)?, &packages))
}

pub fn check(source: &str, packages: &[String]) -> Vec<String> {
    let listed = listed(source);
    let present: BTreeSet<&str> = packages.iter().map(String::as_str).collect();
    let missing = present.difference(&listed).map(|dir| {
        format!("{README}: the Integration Plugin and Livecell tables do not link the package {PLUGINS}{dir}")
    });
    let stale = listed.difference(&present).map(|dir| {
        format!("{README}: the package tables link {dir}/README.md, but {PLUGINS}{dir} has no Cargo.toml")
    });
    missing.chain(stale).collect()
}

/// 两节内表格行里的 `](dir/README.md)` 目标目录；其余小节与表外散文不计。
fn listed(source: &str) -> BTreeSet<&str> {
    let mut inside = false;
    let mut dirs = BTreeSet::new();
    for line in source.lines() {
        if line.starts_with("## ") {
            inside = SECTIONS.contains(&line.trim_end());
            continue;
        }
        if !inside || !line.trim_start().starts_with('|') {
            continue;
        }
        for rest in line.split(LINK).skip(1) {
            if let Some((dir, _)) = rest.split_once(TARGET) {
                if !dir.contains(['(', ')', ' ', '#']) && !dir.starts_with("..") {
                    dirs.insert(dir);
                }
            }
        }
    }
    dirs
}
