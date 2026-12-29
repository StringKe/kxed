//! `ai docs` 命令把手册路径写死在目录表里打印给使用者，手册移动或改名后命令仍会照旧输出失效的路径。

use super::{Tracked, read};
use anyhow::Result;
use std::path::Path;

pub(super) const CATALOG: &str = "crates/kxed/src/app/cli/builtin/ai/docs/catalog.rs";
const FIELD: &str = "docs: &[";

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    Ok(check(&read(root, CATALOG)?, tracked))
}

pub(super) fn check(source: &str, tracked: &Tracked) -> Vec<String> {
    let paths = paths(source);
    if paths.is_empty() {
        return vec![format!(
            "{CATALOG}: no `{FIELD}` list with document paths found; update docs_check/cli_catalog.rs if the entry layout changed"
        )];
    }
    paths
        .into_iter()
        .filter(|(_, path)| !tracked.is_file(path))
        .map(|(line, path)| {
            format!("{CATALOG}:{line}: `{path}` does not exist; point the entry at the document's current path")
        })
        .collect()
}

/// 每个条目 `docs` 列表里的路径与所在行号。
fn paths(source: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut inside = false;
    for (index, line) in source.lines().enumerate() {
        let list = match line.split_once(FIELD) {
            Some((_, rest)) => {
                inside = true;
                rest
            }
            None => line,
        };
        if !inside {
            continue;
        }
        let (list, closed) = match list.split_once(']') {
            Some((list, _)) => (list, true),
            None => (list, false),
        };
        found.extend(
            list.split('"')
                .skip(1)
                .step_by(2)
                .map(|path| (index + 1, path)),
        );
        inside = !closed;
    }
    found
}
