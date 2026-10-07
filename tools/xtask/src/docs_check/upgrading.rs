//! 仓库不打 tag，应用按 rev 固定依赖；UPGRADING 每个小节第一段写「引入提交：」加短哈希与日期，
//! 固定在旧 rev 的应用据此判断哪些小节适用。

use crate::support;
use anyhow::Result;
use std::path::Path;
use std::process::Command;

pub const UPGRADING: &str = "docs/UPGRADING.md";
const LEAD: &str = "引入提交：";
const ENTRY: &str = "`<8 hex>`（YYYY-MM-DD）";
/// 改动尚未提交时的占位，提交后在紧随的文档提交里换成该提交的 [`ENTRY`]；
/// 文件已无未提交改动时占位仍在，说明替换被漏掉，`committed` 为 true 时判为失败。
const UNRELEASED: &str = "Unreleased";

pub fn check(source: &str, committed: bool) -> Vec<String> {
    let mut failures = Vec::new();
    let mut fenced = false;
    let mut open: Option<(usize, &str)> = None;
    for (index, line) in source.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced || line.trim().is_empty() {
            continue;
        }
        if let Some(title) = line.strip_prefix("## ") {
            if let Some((at, title)) = open.replace((index + 1, title.trim())) {
                failures.push(missing(at, title));
            }
            continue;
        }
        if let Some((at, title)) = open.take() {
            if let Err(problem) = entries(line, committed) {
                failures.push(format!("{UPGRADING}:{at}: section `{title}` {problem}"));
            }
        }
    }
    if let Some((at, title)) = open {
        failures.push(missing(at, title));
    }
    failures
}

/// 暂存区与工作区相对 HEAD 都没有改动时为 true。
pub fn committed(root: &Path) -> Result<bool> {
    let output = support::output(Command::new("git").current_dir(root).args([
        "status",
        "--porcelain",
        "--",
        UPGRADING,
    ]))?;
    Ok(output.stdout.trim_ascii().is_empty())
}

fn missing(line: usize, title: &str) -> String {
    format!("{UPGRADING}:{line}: section `{title}` has no {LEAD} paragraph")
}

/// 「引入提交：」之后是一个或多个 [`ENTRY`] 或 [`UNRELEASED`]，以「、」分隔。
fn entries(line: &str, committed: bool) -> Result<(), String> {
    let Some(list) = line.strip_prefix(LEAD) else {
        return Err(format!("must open with a {LEAD} paragraph"));
    };
    for entry in list.split('、') {
        if committed && entry == UNRELEASED {
            return Err(format!(
                "still lists {UNRELEASED} although {UPGRADING} has no uncommitted changes; replace it with the commit as {ENTRY}"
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
