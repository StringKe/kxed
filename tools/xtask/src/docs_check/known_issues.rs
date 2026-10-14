//! 故障矩阵与验收记录只认 KNOWN-ISSUES 的行锚点。缺锚点的行引用不了，作者只能临时补锚点或改链节标题绕过，
//! 所以每个表格行都要带一个不与其他行或标题锚点重名的 `<a id>`。

use super::fault_matrix::KNOWN_ISSUES;
use super::markdown::outline;
use super::slug::Slugger;
use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(KNOWN_ISSUES) {
        return Ok(Vec::new());
    }
    Ok(check(&read(root, KNOWN_ISSUES)?))
}

pub fn check(source: &str) -> Vec<String> {
    let outline = outline(source);
    let mut slugger = Slugger::default();
    let headings: BTreeSet<String> = outline
        .headings
        .iter()
        .map(|heading| slugger.anchor(&heading.text))
        .collect();
    let mut seen = BTreeSet::new();
    let mut failures = Vec::new();
    for row in outline.tables.iter().flat_map(|table| &table.rows) {
        let ids: Vec<&String> = row.cells.iter().flat_map(|cell| &cell.ids).collect();
        if ids.is_empty() {
            failures.push(format!(
                "{KNOWN_ISSUES}:{}: a table row needs a row anchor `<a id=\"...\"></a>` at the start of its first cell",
                row.line
            ));
        }
        for id in ids {
            if headings.contains(id) || !seen.insert(id.clone()) {
                failures.push(format!(
                    "{KNOWN_ISSUES}:{}: row anchor `{id}` is already a heading anchor or another row's anchor",
                    row.line
                ));
            }
        }
    }
    failures
}
