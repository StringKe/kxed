//! 记录的代码身份是下一轮 `--affected` 的起点和读者 `git show` 的对象，rebase 前的本地提交不在 main 上，gc 后就找不到；
//! 记录的「收口身份」行（没有时「代码」行）与索引「代码身份」列的身份（`收口身份` 优先，其次 `代码身份`，否则第一个提交哈希）必须是 HEAD 的祖先。
//! 以 PASS 开头的格子写了没接 `-> PASS` 的 FAIL 是把首跑失败混写成全绿，要写成 `FAIL -> PASS`。

use super::commits::{is_hash, resolve, Reach};
use super::markdown::{outline, Cell};
use super::verification_index::INDEX;
use super::verification_unknowns::{applies, fail_tokens, DIRECTORY};
use super::{read, Tracked};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// rebase 过的记录另写收口身份，它才是 main 上的提交，写了就以它为准。
const CLOSING: &str = "收口身份";
const CODE_COLUMN: &str = "代码身份";
/// 记录里写身份的行的首格，靠前的优先。
const ROWS: &[&str] = &[CLOSING, "代码"];
/// 格子里的身份标签，靠前的优先。
const LABELS: &[&str] = &[CLOSING, CODE_COLUMN];
const PASS: &str = "PASS";
const MIXED: &str = "a cell that starts with PASS names a FAIL without `-> PASS`; a run that failed first and passed later is `FAIL -> PASS`, in the summary row and in the commit subject alike";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut failures = Vec::new();
    for name in tracked.files_in(DIRECTORY) {
        if !name.ends_with(".md") {
            continue;
        }
        let document = format!("{DIRECTORY}/{name}");
        let source = read(root, &document)?;
        let cited = identities(&source, document == INDEX);
        found.extend(
            cited
                .into_iter()
                .map(|(line, hash)| (document.clone(), line, hash)),
        );
        if applies(&name) {
            failures.extend(pass_with_fail(&document, &source));
        }
    }
    let hashes: BTreeSet<String> = found.iter().map(|(_, _, hash)| hash.clone()).collect();
    failures.extend(check(&found, &resolve(root, &hashes)?));
    Ok(failures)
}

/// 记录里首格为「收口身份」的行（没有时取「代码」行），或索引里「代码身份」列的格子，各自给出的身份与行号。
pub fn identities(source: &str, index: bool) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for table in outline(source).tables {
        let column = match index {
            true => table
                .head
                .iter()
                .position(|cell| cell.text.trim() == CODE_COLUMN),
            false => Some(1),
        };
        let Some(column) = column else {
            continue;
        };
        for row in &table.rows {
            let first = row.cells.first().map_or("", |cell| cell.text.trim());
            let kind = match index {
                true => Some(CODE_COLUMN),
                false => ROWS.iter().copied().find(|label| *label == first),
            };
            let hash = row.cells.get(column).and_then(identity);
            if let (Some(kind), Some(hash)) = (kind, hash) {
                found.push((kind, row.line, hash));
            }
        }
    }
    let closed = found.iter().any(|(kind, ..)| *kind == CLOSING);
    found
        .into_iter()
        .filter(|(kind, ..)| !closed || *kind == CLOSING)
        .map(|(_, line, hash)| (line, hash))
        .collect()
}

/// 标签之后紧跟的哈希，没有标签时取格子里第一个提交哈希。
pub fn identity(cell: &Cell) -> Option<String> {
    for label in LABELS {
        for (at, _) in cell.text.match_indices(label) {
            let rest = cell.text[at + label.len()..].trim_start();
            let named = cell
                .code
                .iter()
                .find(|code| is_hash(code) && rest.starts_with(code.as_str()));
            if let Some(hash) = named {
                return Some(hash.clone());
            }
        }
    }
    cell.code.iter().find(|code| is_hash(code)).cloned()
}

pub fn check(found: &[(String, usize, String)], reach: &BTreeMap<String, Reach>) -> Vec<String> {
    let mut failures = Vec::new();
    for (document, line, hash) in found {
        let problem = match reach.get(hash) {
            Some(Reach::Ancestor) => continue,
            Some(Reach::Unreachable) => "is not in HEAD's history; write the pushed commit on main as 收口身份 (the one with the same tree, or its nearest ancestor on main when none has it) and describe the local commit in words",
            Some(Reach::NotCommit) | None => "names no unique commit in this repository; write the pushed commit on main as 收口身份",
        };
        failures.push(format!(
            "{document}:{line}: the code identity `{hash}` {problem}"
        ));
    }
    failures
}

/// 任何表格里以 PASS 开头、散文里有没接 `-> PASS` 的 FAIL 词元的格子。
pub fn pass_with_fail(document: &str, source: &str) -> Vec<String> {
    let outline = outline(source);
    let rows = outline.tables.iter().flat_map(|table| &table.rows);
    rows.filter(|row| {
        row.cells
            .iter()
            .any(|cell| cell.text.trim_start().starts_with(PASS) && fail_tokens(cell).1)
    })
    .map(|row| format!("{document}:{}: {MIXED}", row.line))
    .collect()
}
