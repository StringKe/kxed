//! 故障矩阵是可靠性证据的索引：格子写成 PASS 却没有记录，或写 UNKNOWN 却找不到登记的缺口，读者会按错的结论上线。
//! UNKNOWN 必须链到已知问题表格里用 `<a id>` 标出的具体行，只链节标题说明不了缺的是哪一项。PASS 写出实际运行的
//! revision：一份记录里的场景可能跑在文件名之外的提交上，不写出来读者会把落后几百个提交的结果当成当前代码的证据。

use super::commits::is_hash;
use super::markdown::{outline, Cell};
use super::{read, Tracked};
use anyhow::Result;
use percent_encoding::percent_decode_str;
use std::collections::BTreeSet;
use std::path::Path;

pub const MATRIX: &str = "docs/FAULT-MATRIX.md";
pub const KNOWN_ISSUES: &str = "docs/KNOWN-ISSUES.md";
const NOT_APPLICABLE: &str = "不适用";
/// 表头以这些词开头的列描述场景，其余列是证据格。
pub const LABELS: &[&str] = &["能力", "故障", "放置"];
/// 表头含这一列的表说明故障怎么做，不是证据表。
const METHOD: &str = "做法";

/// KNOWN-ISSUES 表格单元里 `<a id>` 声明的行锚点。
pub fn row_anchors(source: &str) -> BTreeSet<String> {
    let outline = outline(source);
    let cells = outline.tables.iter().flat_map(|table| &table.rows);
    cells
        .flat_map(|row| &row.cells)
        .flat_map(|cell| cell.ids.iter().cloned())
        .collect()
}

/// `target` 是从 `docs/` 下文档写出的链接，指向 KNOWN-ISSUES 的某个行锚点时返回真。
pub fn links_a_row(target: &str, prefix: &str, rows: &BTreeSet<String>) -> bool {
    let decoded = percent_decode_str(target.trim()).decode_utf8_lossy();
    let Some((path, fragment)) = decoded.split_once('#') else {
        return false;
    };
    path == format!("{prefix}KNOWN-ISSUES.md") && rows.contains(fragment)
}

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(MATRIX) || !tracked.is_file(KNOWN_ISSUES) {
        return Ok(Vec::new());
    }
    let rows = row_anchors(&read(root, KNOWN_ISSUES)?);
    let record = |path: &str| read(root, path).ok();
    Ok(check(&read(root, MATRIX)?, tracked, &rows, &record))
}

/// 读取 `docs/verification/` 下记录正文的函数，缺失时返回 `None`。
pub type Records<'a> = &'a dyn Fn(&str) -> Option<String>;

pub fn check(
    source: &str,
    tracked: &Tracked,
    rows: &BTreeSet<String>,
    records: Records,
) -> Vec<String> {
    let mut failures = Vec::new();
    for table in outline(source).tables {
        let heads = table.head.iter().map(|cell| cell.text.trim());
        if heads.clone().any(|head| head == METHOD) {
            continue;
        }
        let evidence: Vec<usize> = heads
            .enumerate()
            .filter(|(_, head)| !LABELS.iter().any(|label| head.starts_with(label)))
            .map(|(index, _)| index)
            .collect();
        for row in &table.rows {
            for index in &evidence {
                let Some(cell) = row.cells.get(*index) else {
                    continue;
                };
                if let Some(problem) = verdict(cell, tracked, rows, records) {
                    failures.push(format!("{MATRIX}:{}: {problem}", row.line));
                }
            }
        }
    }
    failures
}

fn verdict(
    cell: &Cell,
    tracked: &Tracked,
    rows: &BTreeSet<String>,
    records: Records,
) -> Option<String> {
    let text = cell.text.trim();
    if text == NOT_APPLICABLE {
        return None;
    }
    let target = cell.links.first().map(String::as_str).unwrap_or_default();
    if text.starts_with("PASS") {
        let path = target.split('#').next().unwrap_or_default();
        let record = path
            .strip_prefix("verification/")
            .filter(|name| *name != "README.md" && name.ends_with(".md"));
        let Some(name) =
            record.filter(|name| tracked.is_file(&format!("docs/verification/{name}")))
        else {
            return Some(format!(
                "a PASS cell must link a record under docs/verification, found `{target}`"
            ));
        };
        let revisions: Vec<&String> = cell.code.iter().filter(|code| is_hash(code)).collect();
        if revisions.is_empty() {
            return Some(format!("a PASS cell must name the revision its run used in inline code after the link, for example （`f9848c3a`）; `{target}` alone does not say which commit was tested"));
        }
        let body = records(&format!("docs/verification/{name}")).unwrap_or_default();
        if let Some(missing) = revisions.iter().find(|code| !body.contains(code.as_str())) {
            return Some(format!("a PASS cell names revision `{missing}`, which `{target}` never mentions; write the revision or code identity the record reports"));
        }
        return None;
    }
    if text.starts_with("UNKNOWN") {
        return match links_a_row(target, "", rows) {
            true => None,
            false => Some(format!("an UNKNOWN cell must link a row anchor (`<a id>` in a table cell) of {KNOWN_ISSUES}, found `{target}`")),
        };
    }
    Some(format!(
        "a cell holds `{text}`; write a linked PASS, a linked UNKNOWN or {NOT_APPLICABLE}"
    ))
}
