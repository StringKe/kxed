//! 验收记录「未运行」表里记 UNKNOWN 的行必须链到 KNOWN-ISSUES 的行锚点，缺口只靠记录本身会在下一轮被漏掉；
//! 之后补跑通过的项把状态写成 `UNKNOWN -> PASS` 并链到补跑的记录。第 50 轮之前的记录是历史，按日期与 EXEMPT 豁免。

use super::fault_matrix::{links_a_row, row_anchors, KNOWN_ISSUES};
use super::markdown::outline;
use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const DIRECTORY: &str = "docs/verification";
const SECTION: &str = "未运行";
const STATUS: &str = "状态";
const UNKNOWN: &str = "UNKNOWN";
const RESOLVED: &str = "UNKNOWN -> PASS";
/// 早于这一天的记录全部豁免。
const SINCE: &str = "2026-10-14";
/// 与第 50 轮同一天、在本规则之前写成的记录。
const EXEMPT: &[&str] = &[
    "2026-10-14-77f6920a-r49-r6.md",
    "2026-10-14-8bcc43d1-r49-r7.md",
    "2026-10-14-b1d44132-r49-r8.md",
    "2026-10-14-8e613650-r49-r9.md",
    "2026-10-14-d74d980b-r49-wave-r.md",
    "2026-10-14-a4da2aa8-r50-g8-reliability.md",
    "2026-10-14-34fad653-tidb-cron-drain.md",
];

/// `name` 是 `docs/verification/` 下的文件名。
pub fn applies(name: &str) -> bool {
    let dated = name.get(..SINCE.len()).is_some_and(|date| date >= SINCE);
    dated && name.ends_with(".md") && !EXEMPT.contains(&name)
}

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(KNOWN_ISSUES) {
        return Ok(Vec::new());
    }
    let rows = row_anchors(&read(root, KNOWN_ISSUES)?);
    let mut failures = Vec::new();
    for name in tracked.files_in(DIRECTORY) {
        if applies(&name) {
            let document = format!("{DIRECTORY}/{name}");
            failures.extend(check(&document, &read(root, &document)?, tracked, &rows));
        }
    }
    Ok(failures)
}

pub fn check(
    document: &str,
    source: &str,
    tracked: &Tracked,
    rows: &BTreeSet<String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    let tables = outline(source).tables.into_iter();
    for table in tables.filter(|table| table.section.trim() == SECTION) {
        let Some(status) = table
            .head
            .iter()
            .position(|cell| cell.text.trim() == STATUS)
        else {
            let line = table.rows.first().map_or(0, |row| row.line);
            failures.push(format!(
                "{document}:{line}: the {SECTION} table needs a `{STATUS}` column"
            ));
            continue;
        };
        for row in &table.rows {
            let state = row.cells.get(status).map_or("", |cell| cell.text.trim());
            let mut targets = row.cells.iter().flat_map(|cell| &cell.links);
            let problem = match state {
                UNKNOWN if !targets.any(|target| links_a_row(target, "../", rows)) => {
                    "an UNKNOWN row must link its row anchor in docs/KNOWN-ISSUES.md (`<a id>` in a table cell)"
                }
                RESOLVED if !targets.any(|target| rerun(document, target, tracked)) => {
                    "an `UNKNOWN -> PASS` row must link the later record under docs/verification that ran it"
                }
                _ => continue,
            };
            failures.push(format!("{document}:{}: {problem}", row.line));
        }
    }
    failures
}

/// 同目录下另一份记录，链接写成 `<文件名>.md` 或带锚点。
fn rerun(document: &str, target: &str, tracked: &Tracked) -> bool {
    let name = target.split('#').next().unwrap_or_default();
    let path = format!("{DIRECTORY}/{name}");
    !name.contains('/')
        && name.ends_with(".md")
        && name != "README.md"
        && path != document
        && tracked.is_file(&path)
}
