//! 故障矩阵与验收记录只认 KNOWN-ISSUES 的行锚点。缺锚点的行引用不了，作者只能临时补锚点或改链节标题绕过，
//! 所以每个表格行都要带一个不与其他行或标题锚点重名的 `<a id>`。合同文档里写 UNKNOWN 的段落、列表项或表格格同样只链行锚点，链到节标题说明不了缺的是哪一项。

use super::fault_matrix::{row_anchors, KNOWN_ISSUES};
use super::markdown::{line_of, options, outline};
use super::slug::Slugger;
use super::{read, Tracked};
use anyhow::Result;
use percent_encoding::percent_decode_str;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::collections::BTreeSet;
use std::path::Path;

const CHANGELOG: &str = "CHANGELOG.md";
const RECORDS: &str = "docs/verification/";
const UNKNOWN: &str = "UNKNOWN";
const FILE: &str = "KNOWN-ISSUES.md";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(KNOWN_ISSUES) {
        return Ok(Vec::new());
    }
    let source = read(root, KNOWN_ISSUES)?;
    let rows = row_anchors(&source);
    let mut failures = check(&source);
    for document in tracked.files().filter(|file| scoped(file)) {
        failures.extend(unknown_links(document, &read(root, document)?, &rows));
    }
    Ok(failures)
}

/// 验收记录由 `verification_unknowns.rs` 核对，CHANGELOG 记历史链接。
fn scoped(file: &str) -> bool {
    file.ends_with(".md") && file != KNOWN_ISSUES && file != CHANGELOG && !file.starts_with(RECORDS)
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

#[derive(Default)]
struct Unit {
    line: usize,
    unknown: bool,
    targets: Vec<String>,
}

/// 写 UNKNOWN 的段落、列表项或表格格，链到 KNOWN-ISSUES 的片段必须是行锚点。
pub fn unknown_links(document: &str, source: &str, rows: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    let mut current: Option<Unit> = None;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Paragraph | Tag::Item | Tag::TableCell | Tag::Heading { .. })
            | Event::End(
                TagEnd::Paragraph | TagEnd::Item | TagEnd::TableCell | TagEnd::Heading(_),
            ) => settle(document, current.take(), rows, &mut failures),
            Event::Start(Tag::Link { dest_url, .. }) => {
                unit(&mut current, source, range.start)
                    .targets
                    .push(dest_url.to_string());
            }
            Event::Text(text) | Event::Code(text) => {
                let unit = unit(&mut current, source, range.start);
                unit.unknown |= text.contains(UNKNOWN);
            }
            _ => {}
        }
    }
    settle(document, current.take(), rows, &mut failures);
    failures
}

fn unit<'a>(current: &'a mut Option<Unit>, source: &str, offset: usize) -> &'a mut Unit {
    current.get_or_insert_with(|| Unit {
        line: line_of(source, offset),
        ..Unit::default()
    })
}

fn settle(document: &str, unit: Option<Unit>, rows: &BTreeSet<String>, failures: &mut Vec<String>) {
    let Some(unit) = unit.filter(|unit| unit.unknown) else {
        return;
    };
    for target in &unit.targets {
        let decoded = percent_decode_str(target.trim()).decode_utf8_lossy();
        let Some((path, fragment)) = decoded.split_once('#') else {
            continue;
        };
        if path.rsplit('/').next() == Some(FILE) && !rows.contains(fragment) {
            failures.push(format!(
                "{document}:{}: a sentence naming UNKNOWN links `{target}`, which is not a row anchor (`<a id>` in a table cell) of {KNOWN_ISSUES}",
                unit.line
            ));
        }
    }
}
