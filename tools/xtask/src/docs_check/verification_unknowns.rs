//! 验收记录里没有结论的行必须链到 KNOWN-ISSUES 的行锚点：任何表格里的 UNKNOWN、LEAK、「来源未定」、PASS 行里的超出预算与没有 `-> PASS` 的 FAIL（也可链后续记录）。
//! FAIL 按单元格里任意位置的词元认，`FAIL -> PASS` 要在同一格写出修复提交或链接，否则换个措辞或位置就绕过登记；状态列以 FAIL 开头时证据可在同一行。
//! 补跑通过的 `UNKNOWN -> PASS` 链日期不早于本记录的补跑记录，或链本记录里标题含「复跑」「补跑」的节（同一格写出补跑提交时可链任意节）；2026-10-13 之前的记录按日期豁免。

use super::commits::is_hash;
use super::fault_matrix::{links_a_row, row_anchors, KNOWN_ISSUES};
use super::markdown::{outline, Cell, Row};
use super::{read, Tracked};
use anyhow::Result;
use percent_encoding::percent_decode_str;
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
const PASS: &str = "PASS";
/// PASS 行里写间歇超出预算的措辞：不写 FAIL 词元也是一次没登记的失败。
const OVERRUN: &[&str] = &["超出", "超限", "只差"];
const BUDGET: &str = "预算";
/// 页内锚点含这些词时才算写明补跑的节。
const RERUN_SECTIONS: &[&str] = &["复跑", "补跑"];
/// 早于这一天的记录全部豁免。
const SINCE: &str = "2026-10-13";

/// `name` 是 `docs/verification/` 下的文件名。
pub fn applies(name: &str) -> bool {
    let dated = name.get(..SINCE.len()).is_some_and(|date| date >= SINCE);
    dated && name.ends_with(".md")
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
    if let Some(cell) = row
        .cells
        .iter()
        .find(|cell| cell.text.trim().starts_with(RESOLVED))
    {
        let hashed = cell.code.iter().any(|code| is_hash(code));
        let section = targets.iter().any(|target| rerun_section(target, hashed));
        return (!(reran || section)).then_some(
            "an `UNKNOWN -> PASS` row must link the later record under docs/verification that ran it, or a section of this record whose title names 复跑 or 补跑 (any section when the `UNKNOWN -> PASS` cell names the rerun commit `<hash>`)",
        );
    }
    if !anchored {
        if texts.iter().any(|text| text.starts_with(UNKNOWN)) {
            return Some("an UNKNOWN row must link its row anchor in docs/KNOWN-ISSUES.md (`<a id>` in a table cell)");
        }
        if texts
            .iter()
            .any(|text| text.contains(LEAK) || text.contains(UNSETTLED))
        {
            return Some("a row naming a LEAK or a source that is `来源未定` must link its row anchor in docs/KNOWN-ISSUES.md");
        }
        let repaired = row.cells.iter().any(|cell| fail_tokens(cell).0);
        if !repaired
            && texts.iter().any(|text| text.starts_with(PASS))
            && row.cells.iter().any(is_over_budget)
        {
            return Some("a PASS row reporting a run over budget (`超出`, `超限` or `只差` with a `预算` figure) must link its row anchor in docs/KNOWN-ISSUES.md");
        }
    }
    let linked =
        |target: &String| links_a_row(target, "../", rows) || rerun(document, target, tracked);
    let evidence =
        |cell: &Cell| cell.code.iter().any(|code| is_hash(code)) || cell.links.iter().any(&linked);
    let status = texts.iter().any(|text| text.starts_with(FAIL));
    for cell in &row.cells {
        if status && !cell.text.trim().starts_with(FAIL) {
            continue;
        }
        let (fixed, unfixed) = fail_tokens(cell);
        if unfixed && !(anchored || reran) {
            return Some("a FAIL without `-> PASS` must link its row anchor in docs/KNOWN-ISSUES.md or the later record that fixed it");
        }
        let shown = if status {
            row.cells.iter().any(&evidence)
        } else {
            evidence(cell)
        };
        if fixed && !shown {
            return Some("a `FAIL -> PASS` must name the fixing commit (`<hash>`), link the later record or link its row anchor in docs/KNOWN-ISSUES.md, in the same cell unless the cell is a status column starting with FAIL");
        }
    }
    None
}

/// 单元格散文里的 `FAIL` 词元：紧跟 `-> PASS` 的算已修复，其余算未修复；行内代码是引文，`FAIL 0` 是计数，都不算。
fn fail_tokens(cell: &Cell) -> (bool, bool) {
    let prose = prose(cell);
    let (mut fixed, mut unfixed) = (false, false);
    for (at, _) in prose.match_indices(FAIL) {
        let rest = &prose[at + FAIL.len()..];
        if is_word(prose[..at].chars().next_back()) || is_word(rest.chars().next()) {
            continue;
        }
        let rest = rest.trim_start();
        if rest.starts_with(FIXED) {
            fixed = true;
        } else if !counts_zero(rest) {
            unfixed = true;
        }
    }
    (fixed, unfixed)
}

/// 单元格去掉行内代码后的散文：代码是引文，不算记录自己的结论。
fn prose(cell: &Cell) -> String {
    let mut prose = cell.text.clone();
    for code in &cell.code {
        prose = prose.replacen(code.as_str(), "", 1);
    }
    prose
}

/// 散文里有超出预算的措辞，且同时写出预算与数字。
fn is_over_budget(cell: &Cell) -> bool {
    let prose = prose(cell);
    OVERRUN.iter().any(|word| prose.contains(word))
        && prose.contains(BUDGET)
        && prose.bytes().any(|byte| byte.is_ascii_digit())
}

fn counts_zero(rest: &str) -> bool {
    rest.strip_prefix('0')
        .is_some_and(|tail| !tail.starts_with(|c: char| c.is_ascii_digit()))
}

fn is_word(character: Option<char>) -> bool {
    character.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// 本记录里写补跑的节：锚点含「复跑」或「补跑」，或 `UNKNOWN -> PASS` 那一格写出了补跑的提交。
fn rerun_section(target: &str, hashed: bool) -> bool {
    let Some(anchor) = target.trim().strip_prefix('#') else {
        return false;
    };
    let anchor = percent_decode_str(anchor).decode_utf8_lossy();
    hashed || RERUN_SECTIONS.iter().any(|word| anchor.contains(word))
}

/// 同目录下另一份日期不早于本记录的记录，链接写成 `<文件名>.md` 或带锚点；同一天只比日期。
fn rerun(document: &str, target: &str, tracked: &Tracked) -> bool {
    let name = target.split('#').next().unwrap_or_default();
    let path = format!("{DIRECTORY}/{name}");
    let own = document.rsplit('/').next().unwrap_or_default();
    !name.contains('/')
        && name.ends_with(".md")
        && name != "README.md"
        && path != document
        && tracked.is_file(&path)
        && dated(name)
            .zip(dated(own))
            .is_some_and(|(later, own)| later >= own)
}

/// 文件名开头的 `YYYY-MM-DD`。
fn dated(name: &str) -> Option<&str> {
    let date = name.get(..SINCE.len())?;
    let digits = date.bytes().enumerate().all(|(at, byte)| match at {
        4 | 7 => byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    digits.then_some(date)
}
