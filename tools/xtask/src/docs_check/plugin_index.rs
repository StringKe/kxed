//! `crates/plugins/docs/README.md` 的 Integration Plugin 与 Livecell 分层两张表是官方插件与界面层的索引：
//! Integration Plugin 表列出的插件模块集合要等于 `crates/plugins/src/` 下的模块目录集合，Livecell 分层表须覆盖 `engine`、`sdui`、`fly`。

use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const README: &str = "crates/plugins/docs/README.md";
const PLUGINS_SRC: &str = "crates/plugins/src/";
const INTEGRATION_SECTION: &str = "## Integration Plugin";
const LIVECELL_SECTION: &str = "## Livecell 分层";
const LIVECELL_LAYERS: &[&str] = &["engine", "sdui", "fly"];

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(README) {
        return Ok(vec![format!(
            "{README} is missing; it is the official plugin index"
        )]);
    }
    let modules: Vec<String> = tracked
        .files()
        .filter_map(|path| {
            let rest = path.strip_prefix(PLUGINS_SRC)?;
            let (module, tail) = rest.split_once('/')?;
            tail.ends_with(".rs").then(|| module.to_owned())
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(check(&read(root, README)?, &modules))
}

pub fn check(source: &str, modules: &[String]) -> Vec<String> {
    let listed_plugins = listed_in(source, INTEGRATION_SECTION);
    let present_plugins: BTreeSet<String> = modules.iter().cloned().collect();
    let mut failures: Vec<String> = present_plugins
        .difference(&listed_plugins)
        .map(|module| {
            format!(
                "{README}: the Integration Plugin table does not list the plugin module {PLUGINS_SRC}{module}"
            )
        })
        .chain(listed_plugins.difference(&present_plugins).map(|module| {
            format!(
                "{README}: the Integration Plugin table lists `{module}`, but {PLUGINS_SRC}{module} does not exist"
            )
        }))
        .collect();

    let listed_livecell = listed_in(source, LIVECELL_SECTION);
    let expected_livecell: BTreeSet<String> = LIVECELL_LAYERS
        .iter()
        .map(|layer| (*layer).to_owned())
        .collect();
    failures.extend(
        expected_livecell
            .difference(&listed_livecell)
            .map(|layer| format!("{README}: the Livecell 分层 table does not list `{layer}`")),
    );
    failures.extend(
        listed_livecell.difference(&expected_livecell).map(|layer| {
            format!("{README}: the Livecell 分层 table lists unknown layer `{layer}`")
        }),
    );
    failures
}

/// 提取指定二级标题下表格第一列含 `.md)` 链接的行中反引号包裹的模块名，并把连字符规范为下划线。
fn listed_in(source: &str, section: &str) -> BTreeSet<String> {
    let mut inside = false;
    let mut names = BTreeSet::new();
    for line in source.lines() {
        if line.starts_with("## ") {
            inside = line.trim_end() == section;
            continue;
        }
        if !inside {
            continue;
        }
        let Some(first_cell) = line
            .trim_start()
            .strip_prefix('|')
            .and_then(|rest| rest.split('|').next())
        else {
            continue;
        };
        if !has_markdown_link(first_cell) {
            continue;
        }
        if let Some(name) = first_cell.split('`').nth(1) {
            let normalized = name.trim().replace('-', "_");
            if !normalized.is_empty() {
                names.insert(normalized);
            }
        }
    }
    names
}

fn has_markdown_link(cell: &str) -> bool {
    cell.split("](")
        .skip(1)
        .filter_map(|rest| rest.split(')').next())
        .any(|target| target.ends_with(".md"))
}
