//! 验收记录里没有结论的行必须链到 KNOWN-ISSUES 的行锚点：任何表格里的 UNKNOWN、LEAK、「来源未定」与没有 `-> PASS` 的 FAIL（也可链后续记录）。
//! `FAIL -> PASS` 要写出修复提交、链后续记录或行锚点，否则换个归因措辞就绕过登记；补跑通过的 `UNKNOWN -> PASS` 链补跑的记录。
//! 第 50 轮之前的记录是历史，按日期与 EXEMPT 豁免。

use super::commits::is_hash;
use super::fault_matrix::{links_a_row, row_anchors, KNOWN_ISSUES};
use super::markdown::{outline, Row};
use super::{read, Tracked};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const DIRECTORY: &str = "docs/verification";
/// 节名含这个词的表列出没跑的项，要有状态列。
const SECTION: &str = "未运行";
const STATUS: &str = "状态";
const UNKNOWN: &str = "UNKNOWN";
const RESOLVED: &str = "UNKNOWN -> PASS";
const FAIL: &str = "FAIL";
const FIXED: &str = "-> PASS";
const LEAK: &str = "LEAK";
const UNSETTLED: &str = "来源未定";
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
    for table in outline(source).tables {
        let has_status = table.head.iter().any(|cell| cell.text.trim() == STATUS);
        if table.section.contains(SECTION) && !has_status {
            let line = table.rows.first().map_or(0, |row| row.line);
            failures.push(format!(
                "{document}:{line}: a {SECTION} table needs a `{STATUS}` column"
            ));
        }
        for row in &table.rows {
            if let Some(problem) = verdict(document, row, tracked, rows) {
                failures.push(format!("{document}:{}: {problem}", row.line));
            }
        }
    }
    failures
}

fn verdict(
    document: &str,
    row: &Row,
    tracked: &Tracked,
    rows: &BTreeSet<String>,
) -> Option<&'static str> {
    let texts: Vec<&str> = row.cells.iter().map(|cell| cell.text.trim()).collect();
    let targets: Vec<&String> = row.cells.iter().flat_map(|cell| &cell.links).collect();
    let anchored = targets
        .iter()
        .any(|target| links_a_row(target, "../", rows));
    let reran = targets
        .iter()
        .any(|target| rerun(document, target, tracked));
    if texts.iter().any(|text| text.starts_with(RESOLVED)) {
        return (!reran).then_some(
            "an `UNKNOWN -> PASS` row must link the later record under docs/verification that ran it",
        );
    }
    if anchored {
        return None;
    }
    if texts.iter().any(|text| text.starts_with(UNKNOWN)) {
        return Some("an UNKNOWN row must link its row anchor in docs/KNOWN-ISSUES.md (`<a id>` in a table cell)");
    }
    if texts
        .iter()
        .any(|text| text.contains(LEAK) || text.contains(UNSETTLED))
    {
        return Some("a row naming a LEAK or a source that is `来源未定` must link its row anchor in docs/KNOWN-ISSUES.md");
    }
    if reran {
        return None;
    }
    let failed = |fixed: bool| {
        texts
            .iter()
            .any(|text| text.starts_with(FAIL) && text.contains(FIXED) == fixed)
    };
    if failed(false) {
        return Some("a FAIL row without `-> PASS` must link its row anchor in docs/KNOWN-ISSUES.md or the later record that fixed it");
    }
    let names_a_commit = row
        .cells
        .iter()
        .flat_map(|cell| &cell.code)
        .any(|code| is_hash(code));
    (failed(true) && !names_a_commit).then_some(
        "a `FAIL -> PASS` row must name the fixing commit (`<hash>`), link the later record or link its row anchor in docs/KNOWN-ISSUES.md",
    )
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
