//! `docs-check` 失败时贡献者按规则表找实现：`docs/README.md` 的定位表、CONTRIBUTING 的规则模块表
//! 与通过时打印的 `registry::RULES` 各自都要列全本目录的规则模块，漏登记一处，按那一处就查不到对应规则。

use super::markdown::outline;
use super::registry::{Rule, RULES};
use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

const DIRECTORY: &str = "tools/xtask/src/docs_check";
const REGISTRY: &str = "tools/xtask/src/docs_check/registry.rs";
/// （文档, 表头里列出规则模块的那一列的开头）。
const TABLES: &[(&str, &str)] = &[
    ("docs/README.md", "源文件"),
    ("CONTRIBUTING.md", "规则模块"),
];
/// 各规则共用的解析、文件集合、规则清单与运行顺序，不对应单独的约定。
const SHARED: &[&str] = &[
    "markdown.rs",
    "tracked.rs",
    "registry.rs",
    "steps.rs",
    "documents.rs",
    "rust_text.rs",
];

/// 目录下除入口、共用工具与用例之外的 `.rs` 文件。
pub fn modules(files: &[String]) -> BTreeSet<String> {
    files
        .iter()
        .map(String::as_str)
        .filter(|name| *name != "mod.rs" && *name != "tests.rs" && !name.ends_with("_tests.rs"))
        .filter(|name| !SHARED.contains(name))
        .map(str::to_owned)
        .collect()
}

pub fn check(
    document: &str,
    column: &str,
    source: &str,
    modules: &BTreeSet<String>,
) -> Vec<String> {
    let outline = outline(source);
    let found = outline.tables.iter().find_map(|table| {
        let index = table
            .head
            .iter()
            .position(|cell| cell.text.trim().starts_with(column))?;
        Some((table, index))
    });
    let Some((table, index)) = found else {
        return vec![format!("{document} has no table with a `{column}` column listing the docs-check rule modules under {DIRECTORY}")];
    };
    let line = table.rows.first().map_or(0, |row| row.line);
    let listed: BTreeSet<String> = table
        .rows
        .iter()
        .filter_map(|row| row.cells.get(index))
        .flat_map(|cell| cell.code.iter().cloned())
        .collect();
    let missing = modules.difference(&listed).map(|name| format!("{document}:{line}: the rule module {DIRECTORY}/{name} has no row in the `{column}` table; add it, or list it in SHARED of docs_check/rule_tables.rs if it is a shared helper"));
    let stale = listed.difference(modules).map(|name| {
        format!("{document}:{line}: the `{column}` table lists `{name}`, which is not a rule module under {DIRECTORY}")
    });
    missing.chain(stale).collect()
}

/// 打印清单里每个规则模块至少有一条规则，清单写到的模块都真实存在。
pub fn registered(rules: &[Rule], modules: &BTreeSet<String>) -> Vec<String> {
    let listed: BTreeSet<String> = rules
        .iter()
        .flat_map(|rule| rule.modules.iter().map(|name| (*name).to_owned()))
        .collect();
    let missing = modules.difference(&listed).map(|name| format!("{REGISTRY}: the rule module {DIRECTORY}/{name} has no entry in RULES; add the rule it checks to the printed list"));
    let stale = listed.difference(modules).map(|name| {
        format!("{REGISTRY}: RULES names `{name}`, which is not a rule module under {DIRECTORY}")
    });
    missing.chain(stale).collect()
}

/// 不含规则模块目录的仓库（用例里的临时仓库）没有可对照的集合，不检查。
pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let modules = modules(&tracked.rust_files(DIRECTORY));
    let mut failures = Vec::new();
    if modules.is_empty() {
        return Ok(failures);
    }
    failures.extend(registered(RULES, &modules));
    for (document, column) in TABLES {
        if tracked.is_file(document) {
            let source = read(root, document)?;
            failures.extend(check(document, column, &source, &modules));
        }
    }
    Ok(failures)
}
