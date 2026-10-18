//! 验收记录里没有结论的行必须链到 KNOWN-ISSUES 的行锚点：任何表格里的 UNKNOWN、LEAK、「来源未定」、PASS 行与散文段落里的超出预算，以及没有 `-> PASS` 的 FAIL（也可链后续记录）。
//! FAIL 按单元格里任意位置的词元认，`FAIL -> PASS` 要在同一格写出修复提交或链接，否则换个措辞或位置就绕过登记；状态列以 FAIL 开头时证据可在同一行。
//! 补跑通过的 `UNKNOWN -> PASS` 链日期不早于本记录的补跑记录，或链本记录里标题含「复跑」「补跑」的节（同一格写出补跑提交时可链任意节）；2026-10-13 之前的记录按日期豁免。

use super::commits::is_hash;
use super::fault_matrix::{links_a_row, row_anchors, KNOWN_ISSUES};
use super::markdown::{line_of, options, outline, Cell, Row};
use super::{read, Tracked};
use anyhow::Result;
use percent_encoding::percent_decode_str;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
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
/// PASS 行或段落里写超出预算的措辞：不写 FAIL 词元也是一次没登记的失败。
const OVERRUN: &[&str] = &["超出", "超限", "只差", "超过", "高于", "大于"];
const BUDGETS: &[&str] = &["预算", "上限"];
/// 紧贴在超出措辞前的否定：「不超过上限」是合规的结论。
const NEGATIONS: &[&str] = &["不", "未", "没", "没有", "无"];
const OVER_BUDGET_ROW: &str = "a PASS row reporting a run over budget (`超出`, `超过`, `高于` and the like, not negated, with `预算` or `上限` and a figure in one sentence) must link its row anchor in docs/KNOWN-ISSUES.md";
const OVER_BUDGET_PARAGRAPH: &str = "a paragraph naming PASS and a run over budget (`超出`, `超过`, `高于` and the like, not negated, with `预算` or `上限` and a figure in one sentence) must link its row anchor in docs/KNOWN-ISSUES.md";
/// 超出措辞与预算要落在同一句里；逗号不断句，「只差一条，预算 4ms」仍算一句。
const SENTENCE_ENDS: &[char] = &['。', '；', ';', '\n'];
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
    for line in over_budget_paragraphs(source, rows) {
        failures.push(format!("{document}:{line}: {OVER_BUDGET_PARAGRAPH}"));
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
            return Some(OVER_BUDGET_ROW);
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
pub fn fail_tokens(cell: &Cell) -> (bool, bool) {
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

/// 同一句散文里有没被否定的超出措辞、「预算」或「上限」与数字；「」里的界面文案是引文，不算。
fn is_over_budget(cell: &Cell) -> bool {
    unquoted(&prose(cell)).split(SENTENCE_ENDS).any(|sentence| {
        overruns(sentence)
            && BUDGETS.iter().any(|budget| sentence.contains(budget))
            && sentence.bytes().any(|byte| byte.is_ascii_digit())
    })
}

fn overruns(sentence: &str) -> bool {
    OVERRUN.iter().any(|word| {
        sentence.match_indices(word).any(|(at, _)| {
            let before = sentence[..at].trim_end();
            !NEGATIONS.iter().any(|negation| before.ends_with(negation))
        })
    })
}

fn unquoted(prose: &str) -> String {
    let mut depth = 0usize;
    prose
        .chars()
        .filter(|character| match character {
            '「' => {
                depth += 1;
                false
            }
            '」' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0,
        })
        .collect()
}

/// 表格以外的段落与列表项，按 `Cell` 收集散文与链接，与表格行用同一套超预算判定。
fn over_budget_paragraphs(source: &str, rows: &BTreeSet<String>) -> Vec<usize> {
    let mut found = Vec::new();
    let mut current: Option<(usize, Cell)> = None;
    let (mut tables, mut skipped) = (0usize, 0usize);
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Table(_)) => tables += 1,
            Event::End(TagEnd::Table) => tables = tables.saturating_sub(1),
            Event::Start(Tag::Heading { .. } | Tag::CodeBlock(_)) => skipped += 1,
            Event::End(TagEnd::Heading(_) | TagEnd::CodeBlock) => {
                skipped = skipped.saturating_sub(1)
            }
            Event::Start(Tag::Paragraph | Tag::Item)
            | Event::End(TagEnd::Paragraph | TagEnd::Item) => {
                found.extend(
                    current
                        .take()
                        .filter(|(_, unit)| over_budget(unit, rows))
                        .map(|(line, _)| line),
                );
            }
            Event::Start(Tag::Link { dest_url, .. }) if tables == 0 && skipped == 0 => {
                unit(&mut current, source, range.start)
                    .links
                    .push(dest_url.to_string());
            }
            Event::Text(text) if tables == 0 && skipped == 0 => {
                unit(&mut current, source, range.start).text.push_str(&text);
            }
            _ => {}
        }
    }
    found.extend(
        current
            .filter(|(_, unit)| over_budget(unit, rows))
            .map(|(line, _)| line),
    );
    found
}

fn unit<'a>(current: &'a mut Option<(usize, Cell)>, source: &str, offset: usize) -> &'a mut Cell {
    &mut current
        .get_or_insert_with(|| (line_of(source, offset), Cell::default()))
        .1
}

fn over_budget(unit: &Cell, rows: &BTreeSet<String>) -> bool {
    unit.text.contains(PASS)
        && !fail_tokens(unit).0
        && !unit
            .links
            .iter()
            .any(|target| links_a_row(target, "../", rows))
        && is_over_budget(unit)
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
