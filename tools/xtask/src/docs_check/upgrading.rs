//! 仓库不打 tag，应用按 rev 固定依赖；UPGRADING 每个小节第一段写「引入提交：」加短哈希与日期，
//! 固定在旧 rev 的应用据此判断哪些小节适用，所以给小节加表格行的提交也要追加进这一行，按 git 历史核对。

use super::changelog::CHANGELOG;
use super::slug::slug;
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

pub const UPGRADING: &str = "docs/UPGRADING.md";
const LEAD: &str = "引入提交：";
const ENTRY: &str = "`<8 hex>`（YYYY-MM-DD）";
/// 改动所在提交生成前写不出哈希，先写这个占位与改动同提交，收尾提交统一回填；
/// 只放行 `unreleased` 里的小节，即 CHANGELOG `[Unreleased]` 的破坏性变化条目链接到的小节。
const UNRELEASED: &str = "Unreleased";
/// 历史核对的起点（不含）：此前的行由文档同步提交与合并小节的提交搬入，引入提交行记的是改代码的提交。
const SINCE: &str = "a15f458ba";

/// 小节数十个且按时间追加，读者靠首个小节之前的目录按主题查找，所以每个小节都要在目录里有 `(#标题)` 链接。
pub fn check(source: &str, unreleased: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    let mut fenced = false;
    let mut open: Option<(usize, &str)> = None;
    let mut sections = Vec::new();
    let mut preamble = String::new();
    for (index, line) in source.lines().enumerate() {
        if sections.is_empty() && !line.starts_with("## ") {
            preamble.push_str(line);
        }
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced || line.trim().is_empty() {
            continue;
        }
        if let Some(title) = line.strip_prefix("## ") {
            sections.push((index + 1, title.trim()));
            if let Some((at, title)) = open.replace((index + 1, title.trim())) {
                failures.push(missing(at, title));
            }
            continue;
        }
        if let Some((at, title)) = open.take() {
            if let Err(problem) = entries(line, unreleased.contains(&slug(title))) {
                failures.push(format!("{UPGRADING}:{at}: section `{title}` {problem}"));
            }
        }
    }
    if let Some((at, title)) = open {
        failures.push(missing(at, title));
    }
    failures.extend(
        sections
            .into_iter()
            .filter(|(_, title)| !preamble.contains(&format!("(#{title})")))
            .map(|(at, title)| format!("{UPGRADING}:{at}: section `{title}` is missing from the table of contents before the first section")),
    );
    failures
}

fn missing(line: usize, title: &str) -> String {
    format!("{UPGRADING}:{line}: section `{title}` has no {LEAD} paragraph")
}

/// 「引入提交：」之后是一个或多个 [`ENTRY`] 或 [`UNRELEASED`]，以「、」分隔。
fn entries(line: &str, unreleased: bool) -> Result<(), String> {
    let Some(list) = line.strip_prefix(LEAD) else {
        return Err(format!("must open with a {LEAD} paragraph"));
    };
    for entry in list.split('、') {
        if !unreleased && entry == UNRELEASED {
            return Err(format!(
                "lists {UNRELEASED} but no 破坏性变化 entry under [{UNRELEASED}] in {CHANGELOG} links to this section; link it there, or replace {UNRELEASED} with the commit as {ENTRY}"
            ));
        }
        let valid = entry == UNRELEASED
            || entry
                .strip_prefix('`')
                .and_then(|rest| rest.split_once("`（"))
                .and_then(|(hash, rest)| Some((hash, rest.strip_suffix('）')?)))
                .is_some_and(|(hash, date)| is_hash(hash) && is_date(date));
        if !valid {
            return Err(format!(
                "lists `{entry}`; write each commit as {ENTRY} or {UNRELEASED}"
            ));
        }
    }
    Ok(())
}

fn is_hash(text: &str) -> bool {
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    text.len() == 8 && text.bytes().all(hex)
}

fn is_date(text: &str) -> bool {
    let digits = |part: &&str| part.bytes().all(|byte| byte.is_ascii_digit());
    let parts: Vec<&str> = text.split('-').collect();
    parts.iter().map(|part| part.len()).eq([4, 2, 2]) && parts.iter().all(digits)
}

/// 一次改动 UPGRADING 的提交与它的 `-U0` hunk。
pub(super) struct Change {
    pub(super) commit: String,
    pub(super) date: String,
    pub(super) hunks: Vec<Hunk>,
}

/// `start` 是改后文本里的起始行（1 起）；`added` 为 0 时这是删除，删除点在第 `start` 行之后。
pub(super) struct Hunk {
    pub(super) start: usize,
    pub(super) added: usize,
    pub(super) removed: Vec<String>,
}

/// `SINCE` 之后改过 UPGRADING 的提交里，给小节加了表格行却没写进它引入提交行的那些。
pub(super) fn history(root: &Path, source: &str) -> Result<Vec<String>> {
    let range = format!("{SINCE}..HEAD");
    let log = git(
        root,
        &[
            "log",
            "--format=%x01%H %as",
            "-p",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            &range,
            "--",
            UPGRADING,
        ],
    )?;
    let changes = parse_log(&log);
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let head = git(root, &["show", &format!("HEAD:{UPGRADING}")])?;
    Ok(unlisted(source, &gains(&head, &changes)))
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .context("could not run git")?;
    if !output.status.success() {
        bail!(
            "git {} returned {}: {}",
            args[0],
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
    String::from_utf8(output.stdout).context("git printed non-UTF-8")
}

/// `git log --format=%x01%H %as -p -U0` 的输出，由新到旧；hunk 正文按头里的行数读，以 `+++` 开头的新增行不会被当成文件头。
pub(super) fn parse_log(log: &str) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    let mut lines = log.lines();
    while let Some(line) = lines.next() {
        if let Some(header) = line.strip_prefix('\u{1}') {
            let (commit, date) = header.split_once(' ').unwrap_or((header, ""));
            changes.push(Change {
                commit: commit.to_owned(),
                date: date.to_owned(),
                hunks: Vec::new(),
            });
            continue;
        }
        let (Some(change), Some((removed, start, added))) = (changes.last_mut(), hunk_header(line))
        else {
            continue;
        };
        let mut hunk = Hunk {
            start,
            added,
            removed: Vec::with_capacity(removed),
        };
        let mut remaining = removed + added;
        while remaining > 0 {
            let Some(body) = lines.next() else { break };
            if body.starts_with('\\') {
                continue;
            }
            if let Some(text) = body.strip_prefix('-') {
                hunk.removed.push(text.to_owned());
            }
            remaining -= 1;
        }
        change.hunks.push(hunk);
    }
    changes
}

/// `@@ -a,b +c,d @@` 的（b, c, d），省略的行数是 1。
fn hunk_header(line: &str) -> Option<(usize, usize, usize)> {
    let (old, rest) = line.strip_prefix("@@ -")?.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let range = |range: &str| -> Option<(usize, usize)> {
        match range.split_once(',') {
            Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
            None => Some((range.parse().ok()?, 1)),
        }
    };
    let (_, removed) = range(old)?;
    let (start, added) = range(new)?;
    Some((removed, start, added))
}

/// 自下而上逐个 hunk 换回删掉的行，把改后文本退回改前，上方的行号因此不受影响。
fn undo(lines: &mut Vec<String>, hunks: &[Hunk]) {
    for hunk in hunks.iter().rev() {
        let start = if hunk.added == 0 {
            hunk.start
        } else {
            hunk.start.saturating_sub(1)
        };
        let end = (start + hunk.added).min(lines.len());
        lines.splice(start.min(end)..end, hunk.removed.iter().cloned());
    }
}

/// 每个小节代码块之外的表格行数，分隔行不算。
fn rows(lines: &[String]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let mut section: Option<String> = None;
    let mut fenced = false;
    for line in lines {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if let Some(title) = line.strip_prefix("## ").filter(|_| !fenced) {
            counts.entry(title.trim().to_owned()).or_insert(0);
            section = Some(title.trim().to_owned());
        } else if let Some(title) = section.as_ref().filter(|_| !fenced) {
            let cells = line.trim_start().strip_prefix('|').map(str::trim_start);
            if cells.is_some_and(|cells| !cells.starts_with("---") && !cells.starts_with(":-")) {
                *counts.entry(title.clone()).or_insert(0) += 1;
            }
        }
    }
    counts
}

/// （小节标题, 提交, 日期），由新到旧：从 `head` 起逐个提交退回，表格行比改前多的小节记下这个提交。
pub(super) fn gains(head: &str, changes: &[Change]) -> Vec<(String, String, String)> {
    let mut lines: Vec<String> = head.lines().map(str::to_owned).collect();
    let mut after = rows(&lines);
    let mut found = Vec::new();
    for change in changes {
        undo(&mut lines, &change.hunks);
        let before = rows(&lines);
        for (title, count) in &after {
            if *count > before.get(title).copied().unwrap_or(0) {
                found.push((title.clone(), change.commit.clone(), change.date.clone()));
            }
        }
        after = before;
    }
    found
}

/// 现行小节的（标题 -> 引入提交段的行号与条目）。
fn introductions(source: &str) -> BTreeMap<String, (usize, Vec<String>)> {
    let mut found = BTreeMap::new();
    let mut fenced = false;
    let mut open: Option<String> = None;
    for (index, line) in source.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced || line.trim().is_empty() {
            continue;
        }
        if let Some(title) = line.strip_prefix("## ") {
            open = Some(title.trim().to_owned());
        } else if let Some(title) = open.take() {
            let entries = line
                .strip_prefix(LEAD)
                .map(|list| list.split('、').map(str::to_owned).collect());
            found.insert(title, (index + 1, entries.unwrap_or_default()));
        }
    }
    found
}

/// `gained` 由新到旧；一轮里还没回填的加行提交共用一个 `Unreleased`，所以它代替比已列出的最新加行提交更新的那些，更早的每一次都要列出提交。
pub(super) fn unlisted(source: &str, gained: &[(String, String, String)]) -> Vec<String> {
    let introductions = introductions(source);
    let mut backfilled = BTreeSet::new();
    let mut failures = Vec::new();
    for (title, commit, date) in gained {
        let Some((line, entries)) = introductions.get(title) else {
            continue;
        };
        let short = &commit[..commit.len().min(8)];
        let listed = entries.iter().any(|entry| {
            entry
                .strip_prefix('`')
                .is_some_and(|rest| rest.starts_with(short))
        });
        if listed {
            backfilled.insert(title.as_str());
            continue;
        }
        let unreleased = entries.iter().any(|entry| entry == UNRELEASED);
        if unreleased && !backfilled.contains(title.as_str()) {
            continue;
        }
        failures.push(format!("{UPGRADING}:{line}: section `{title}` gained table rows in commit `{short}`, which its {LEAD} paragraph does not list; append `{short}`（{date}）"));
    }
    failures
}
