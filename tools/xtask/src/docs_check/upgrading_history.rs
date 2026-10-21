//! UPGRADING 小节的引入提交行记的是改代码的提交：同一提交还改了 `docs/` 与 `CHANGELOG.md` 之外的文件、又给小节加了表格行，
//! 就要列进这个小节的引入提交行；只改文档的补写提交不算。按 git 历史逐个提交退回比对，改名的小节按它在目录里的位置接上旧标题。

use super::upgrading::{LEAD, UNRELEASED, UPGRADING};
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

/// 历史核对的起点（不含）：此前的行由文档同步提交与合并小节的提交搬入，没有按改代码的提交登记。
const SINCE: &str = "a15f458ba";
const CHANGELOG: &str = "CHANGELOG.md";

/// 一次改动 UPGRADING 的提交与它的 `-U0` hunk；`code` 表示同一提交还改了文档以外的文件。
pub(super) struct Change {
    pub(super) commit: String,
    pub(super) date: String,
    pub(super) code: bool,
    pub(super) hunks: Vec<Hunk>,
}

/// `start` 是改后文本里的起始行（1 起）；`added` 为 0 时这是删除，删除点在第 `start` 行之后。
pub(super) struct Hunk {
    pub(super) start: usize,
    pub(super) added: usize,
    pub(super) removed: Vec<String>,
}

/// `SINCE` 之后改过 UPGRADING 的代码提交里，给小节加了表格行却没写进它引入提交行的那些。
pub(super) fn history(root: &Path, source: &str) -> Result<Vec<String>> {
    let range = format!("{SINCE}..HEAD");
    let base = ["log", "--no-renames", &range];
    let patches = [
        &base[..],
        &[
            "--format=%x01%H %as",
            "-p",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--",
            UPGRADING,
        ],
    ]
    .concat();
    let mut changes = parse_log(&git(root, &patches)?);
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let files = [
        &base[..],
        &[
            "--format=%x01%H",
            "--name-only",
            "--full-diff",
            "--",
            UPGRADING,
        ],
    ]
    .concat();
    let code = code_commits(&git(root, &files)?);
    for change in &mut changes {
        change.code = code.contains(&change.commit);
    }
    let head = git(root, &["show", &format!("HEAD:{UPGRADING}")])?;
    let current = renames(&rows(&lines(&head)), &rows(&lines(source)));
    let gained = gains(&head, &changes)
        .into_iter()
        .map(|(title, commit, date)| (current.get(&title).cloned().unwrap_or(title), commit, date))
        .collect::<Vec<_>>();
    Ok(unlisted(source, &gained))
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

/// `git log --format=%x01%H --name-only` 的输出里，改了 `docs/` 与 `CHANGELOG.md` 以外文件的提交。
pub(super) fn code_commits(log: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut commit = None;
    for line in log.lines() {
        if let Some(hash) = line.strip_prefix('\u{1}') {
            commit = Some(hash.trim());
        } else if let Some(hash) = commit.filter(|_| !line.trim().is_empty()) {
            if !line.starts_with("docs/") && line.trim() != CHANGELOG {
                found.insert(hash.to_owned());
            }
        }
    }
    found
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
                code: false,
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

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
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

/// 按出现顺序的（小节标题, 代码块之外的表格行数），分隔行不算。
fn rows(lines: &[String]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    let mut section: Option<usize> = None;
    let mut fenced = false;
    for line in lines {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if let Some(title) = line.strip_prefix("## ").filter(|_| !fenced) {
            let title = title.trim();
            section = Some(match counts.iter().position(|(known, _)| known == title) {
                Some(index) => index,
                None => {
                    counts.push((title.to_owned(), 0));
                    counts.len() - 1
                }
            });
        } else if let Some(index) = section.filter(|_| !fenced) {
            let cells = line.trim_start().strip_prefix('|').map(str::trim_start);
            if cells.is_some_and(|cells| !cells.starts_with("---") && !cells.starts_with(":-")) {
                counts[index].1 += 1;
            }
        }
    }
    counts
}

/// 改前标题 -> 改后标题：两边都有的标题作锚点，同一锚点之后消失的旧标题与新出现的标题个数相同时按顺序配对。
fn renames(before: &[(String, usize)], after: &[(String, usize)]) -> BTreeMap<String, String> {
    let titles = |rows: &[(String, usize)]| {
        rows.iter()
            .map(|(title, _)| title.clone())
            .collect::<BTreeSet<_>>()
    };
    let (kept_before, kept_after) = (titles(before), titles(after));
    let orphans = |rows: &[(String, usize)], other: &BTreeSet<String>| {
        let mut anchor: Option<String> = None;
        let mut found: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
        for (title, _) in rows {
            if other.contains(title) {
                anchor = Some(title.clone());
            } else {
                found.entry(anchor.clone()).or_default().push(title.clone());
            }
        }
        found
    };
    let added = orphans(after, &kept_before);
    orphans(before, &kept_after)
        .into_iter()
        .filter_map(|(anchor, old)| {
            added
                .get(&anchor)
                .filter(|new| new.len() == old.len())
                .map(|new| old.into_iter().zip(new.iter().cloned()))
        })
        .flatten()
        .collect()
}

/// （HEAD 里的小节标题, 提交, 日期），由新到旧：从 `head` 起逐个提交退回，代码提交让小节表格行变多时记下它；被删掉的小节不再追溯。
pub(super) fn gains(head: &str, changes: &[Change]) -> Vec<(String, String, String)> {
    let mut lines = lines(head);
    let mut after = rows(&lines);
    let mut keys: BTreeMap<String, Option<String>> = after
        .iter()
        .map(|(title, _)| (title.clone(), Some(title.clone())))
        .collect();
    let mut found = Vec::new();
    for change in changes {
        undo(&mut lines, &change.hunks);
        let before = rows(&lines);
        let renamed = renames(&before, &after);
        let before_keys: BTreeMap<String, Option<String>> = before
            .iter()
            .map(|(title, _)| {
                let now = renamed.get(title).unwrap_or(title);
                (title.clone(), keys.get(now).cloned().flatten())
            })
            .collect();
        for (title, count) in after.iter().filter(|_| change.code) {
            let Some(key) = keys.get(title).cloned().flatten() else {
                continue;
            };
            let previous: usize = before
                .iter()
                .filter(|(old, _)| before_keys[old].as_ref() == Some(&key))
                .map(|(_, count)| count)
                .sum();
            if *count > previous {
                found.push((key, change.commit.clone(), change.date.clone()));
            }
        }
        after = before;
        keys = before_keys;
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
        let short = &commit[..commit.len().min(8)];
        let Some((line, entries)) = introductions.get(title) else {
            failures.push(format!("{UPGRADING}: section `{title}` gained table rows in commit `{short}`, but no current section has that title and its rename could not be followed; rename a section in place without moving it, then list `{short}`（{date}）under the new title"));
            continue;
        };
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
