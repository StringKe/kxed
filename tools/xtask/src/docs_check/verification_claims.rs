//! 记录的代码身份是下一轮 `--affected` 的起点和读者 `git show` 的对象，rebase 前的本地提交不在 main 上，gc 后就找不到；
//! 记录里首格为「收口身份」「代码身份」或「代码」的行、索引「代码身份」列与 HEAD 历史里提交标题写的哈希都必须是 HEAD 的祖先。
//! 以 PASS 开头的格子写了没接 `-> PASS` 的 FAIL 是把首跑失败混写成全绿，要写成 `FAIL -> PASS`。

use super::commits::{is_hash, resolve, Reach};
use super::markdown::{outline, Cell};
use super::verification_index::INDEX;
use super::verification_unknowns::{applies, fail_tokens, DIRECTORY};
use super::{read, Tracked};
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

/// rebase 过的记录另写收口身份，它才是 main 上的提交，写了就以它为准。
const CLOSING: &str = "收口身份";
const CODE_COLUMN: &str = "代码身份";
/// 记录里写身份的行的首格；verify-all 生成的记录写「代码身份」行。有收口身份时只核对它。
const ROWS: &[&str] = &[CLOSING, CODE_COLUMN, "代码"];
/// 格子里的身份标签，靠前的优先。
const LABELS: &[&str] = &[CLOSING, CODE_COLUMN];
/// 已推送到 main、标题里写了 rebase 前本地提交的两个提交；main 只追加，标题无法改写。
const PUSHED_SUBJECTS: &[&str] = &[
    "a38356bb9dae4464015b7fea6e220b245bd30261",
    "184e97a54ea567b5ecea3b2b11cbbcb8cfa6a5b9",
];
const PASS: &str = "PASS";
const MIXED: &str = "a cell that starts with PASS names a FAIL without `-> PASS`; a run that failed first and passed later is `FAIL -> PASS`";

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
    let subjects = subject_hashes(&history(root)?);
    let hashes: BTreeSet<String> = found
        .iter()
        .map(|(_, _, hash)| hash.clone())
        .chain(subjects.iter().map(|(_, hash)| hash.clone()))
        .collect();
    let reach = resolve(root, &hashes)?;
    failures.extend(check(&found, &reach));
    failures.extend(check_subjects(&subjects, &reach));
    Ok(failures)
}

/// HEAD 历史里每个提交的全长哈希与标题。
fn history(root: &Path) -> Result<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["log", "--format=%H %s", "HEAD"])
        .output()
        .context("could not run git log")?;
    if !output.status.success() {
        bail!(
            "git log returned {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
    String::from_utf8(output.stdout).context("git log printed non-UTF-8")
}

/// `git log --format='%H %s'` 每行标题里的提交哈希，跳过 `PUSHED_SUBJECTS`。
pub fn subject_hashes(log: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in log.lines() {
        let Some((commit, subject)) = line.split_once(' ') else {
            continue;
        };
        if PUSHED_SUBJECTS.contains(&commit) {
            continue;
        }
        let words = subject.split(|character: char| !character.is_ascii_alphanumeric());
        for word in words.filter(|word| is_identity(word)) {
            found.push((commit.to_owned(), word.to_owned()));
        }
    }
    found
}

pub fn check_subjects(found: &[(String, String)], reach: &BTreeMap<String, Reach>) -> Vec<String> {
    found
        .iter()
        .filter(|(_, hash)| reach.get(hash) != Some(&Reach::Ancestor))
        .map(|(commit, hash)| format!("commit {}: the subject names `{hash}`, which is not a commit in HEAD's history; reword the unpushed commit to name the commit on main", &commit[..commit.len().min(9)]))
        .collect()
}

/// 本仓库的短哈希，或 verify-all 写进记录的 40 位全长哈希。
fn is_identity(text: &str) -> bool {
    is_hash(text)
        || (text.len() == 40
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
}

/// 记录里首格为「收口身份」的行（没有时取「代码身份」与「代码」行），或索引里「代码身份」列的格子，各自给出的身份与行号。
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
                .find(|code| is_identity(code) && rest.starts_with(code.as_str()));
            if let Some(hash) = named {
                return Some(hash.clone());
            }
        }
    }
    cell.code.iter().find(|code| is_identity(code)).cloned()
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
