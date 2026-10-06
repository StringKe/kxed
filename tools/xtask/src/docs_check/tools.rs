//! CONTRIBUTING 的前置工具表与 `cargo xtask doctor` 检查的工具是同一份清单，任一边增删都要同步另一边。

use super::markdown::outline;
use std::collections::BTreeSet;

pub const CONTRIBUTING: &str = "CONTRIBUTING.md";
const SECTION: &str = "前置工具";

pub fn check(source: &str, tools: &[&str]) -> Vec<String> {
    let outline = outline(source);
    let Some(table) = outline
        .tables
        .iter()
        .find(|table| table.section.trim() == SECTION)
    else {
        return vec![format!("{CONTRIBUTING} has no table under {SECTION}")];
    };
    let mut listed = BTreeSet::new();
    let mut failures = Vec::new();
    for row in &table.rows {
        for name in row
            .cells
            .first()
            .map_or("", |cell| cell.text.as_str())
            .split('、')
            .map(strip_note)
            .filter(|name| !name.is_empty())
        {
            if !tools.contains(&name) {
                failures.push(format!("{CONTRIBUTING}:{}: {SECTION} lists `{name}`, which `cargo xtask doctor` does not check", row.line));
            }
            listed.insert(name.to_owned());
        }
    }
    for tool in tools.iter().filter(|tool| !listed.contains(**tool)) {
        failures.push(format!("{CONTRIBUTING} section {SECTION} has no row for `{tool}`, which `cargo xtask doctor` checks"));
    }
    failures
}

/// 去掉 `vp（Vite+）` 这类括注。
fn strip_note(name: &str) -> &str {
    name.split(['（', '(']).next().unwrap_or_default().trim()
}
