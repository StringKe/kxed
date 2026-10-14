//! 文档里反引号包住的提交哈希必须是 HEAD 的祖先：rebase 前的分支哈希不在 main 上，迟早随 gc 消失，
//! 读者按它找不到对应源码。`docs/verification/` 记录的是当时实际运行的 revision，不在检查范围。

use super::markdown::outline;
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Ancestor,
    Unreachable,
    NotCommit,
}

pub fn skipped(document: &str) -> bool {
    document.starts_with("docs/verification/") || document.starts_with(".local/")
}

/// 7 到 12 位、同时含数字与 `a-f` 的小写十六进制行内代码，即本仓库的短哈希写法；纯数字是字节数这类数值，
/// 40 位全长哈希用于固定外部仓库的版本（如 FLY-DESIGN 的 Ant Design），都不当作本仓库的提交。
pub fn candidates(source: &str) -> Vec<(usize, String)> {
    outline(source)
        .inline_code
        .into_iter()
        .filter(|(_, code)| is_hash(code))
        .collect()
}

pub fn is_hash(text: &str) -> bool {
    (7..=12).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && text.bytes().any(|byte| byte.is_ascii_digit())
        && text.bytes().any(|byte| byte.is_ascii_lowercase())
}

pub fn check(found: &[(String, usize, String)], reach: &BTreeMap<String, Reach>) -> Vec<String> {
    let mut failures = Vec::new();
    for (document, line, hash) in found {
        let problem = match reach.get(hash) {
            Some(Reach::Ancestor) => continue,
            Some(Reach::Unreachable) => "is a commit that HEAD does not contain; cite the commit on main with the same subject",
            Some(Reach::NotCommit) | None => "looks like a commit hash but names no unique commit in this repository; cite a commit that HEAD contains",
        };
        failures.push(format!("{document}:{line}: `{hash}` {problem}"));
    }
    failures
}

/// 一次 `git cat-file --batch-check` 判定全部候选，只对确实是提交的再问 `merge-base --is-ancestor`。
pub fn resolve(root: &Path, hashes: &BTreeSet<String>) -> Result<BTreeMap<String, Reach>> {
    let mut reach = BTreeMap::new();
    if hashes.is_empty() {
        return Ok(reach);
    }
    let mut child = Command::new("git")
        .current_dir(root)
        .args(["cat-file", "--batch-check=%(objectname)"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run git cat-file")?;
    let mut input = String::new();
    for hash in hashes {
        input.push_str(&format!("{hash}^{{commit}}\n"));
    }
    child
        .stdin
        .take()
        .context("git cat-file has no stdin")?
        .write_all(input.as_bytes())?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "git cat-file returned {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let answers = String::from_utf8(output.stdout).context("git cat-file printed non-UTF-8")?;
    for (hash, answer) in hashes.iter().zip(answers.lines()) {
        let resolved = match answer.split_once(' ') {
            None => ancestor(root, answer)?,
            Some(_) => Reach::NotCommit,
        };
        reach.insert(hash.clone(), resolved);
    }
    Ok(reach)
}

fn ancestor(root: &Path, commit: &str) -> Result<Reach> {
    let status = Command::new("git")
        .current_dir(root)
        .args(["merge-base", "--is-ancestor", commit, "HEAD"])
        .status()
        .context("could not run git merge-base")?;
    match status.code() {
        Some(0) => Ok(Reach::Ancestor),
        Some(1) => Ok(Reach::Unreachable),
        _ => bail!("git merge-base --is-ancestor {commit} HEAD returned {status}"),
    }
}
