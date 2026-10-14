//! `cargo xtask upgrading --since <rev>`：应用固定在旧 rev 时，按 UPGRADING 各小节「引入提交：」列出升级到 HEAD 要处理的小节。
//! 只读不改文件；小节的引入提交里有一项不是 `<rev>` 的祖先（含还没回填的 `Unreleased`）就列出。

use crate::support;
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

pub const USAGE: &str = "upgrading --since <rev>";
const UPGRADING: &str = "docs/UPGRADING.md";
const LEAD: &str = "引入提交：";
const UNRELEASED: &str = "Unreleased";

/// 一个二级小节：标题与「引入提交：」列出的短哈希，`unreleased` 表示列了 `Unreleased`。
#[derive(Debug, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub commits: Vec<String>,
    pub unreleased: bool,
}

pub fn run(args: Vec<String>) -> Result<()> {
    let since = match args.as_slice() {
        [flag, rev] if flag == "--since" => rev.clone(),
        _ => bail!("usage: cargo xtask {USAGE}"),
    };
    let root = support::workspace_root();
    let base = git(
        &root,
        &["rev-parse", "--verify", &format!("{since}^{{commit}}")],
    )
    .with_context(|| format!("{since} is not a commit in this repository"))?;
    let source = std::fs::read_to_string(root.join(UPGRADING))
        .with_context(|| format!("could not read {UPGRADING}"))?;
    let mut pending = Vec::new();
    for section in sections(&source) {
        let mut newer = Vec::new();
        for commit in &section.commits {
            if !ancestor(&root, commit, &base)? {
                newer.push(commit.clone());
            }
        }
        if section.unreleased {
            newer.push(UNRELEASED.to_owned());
        }
        if !newer.is_empty() {
            pending.push((section.title, newer));
        }
    }
    if pending.is_empty() {
        println!("no {UPGRADING} section applies when upgrading from {since} to HEAD");
        return Ok(());
    }
    println!(
        "{} {UPGRADING} sections apply when upgrading from {since} to HEAD, in file order:",
        pending.len()
    );
    for (title, commits) in pending {
        println!("  - {title} (introduced in {})", commits.join(", "));
    }
    Ok(())
}

/// 每个 `## ` 小节第一段的「引入提交：」项；格式由 docs-check 的 `upgrading` 规则保证，这里只取哈希。
pub fn sections(source: &str) -> Vec<Section> {
    let mut found = Vec::new();
    let mut fenced = false;
    let mut open: Option<String> = None;
    for line in source.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced || line.trim().is_empty() {
            continue;
        }
        if let Some(title) = line.strip_prefix("## ") {
            open = Some(title.trim().to_owned());
            continue;
        }
        let (Some(title), Some(list)) = (open.take(), line.strip_prefix(LEAD)) else {
            continue;
        };
        let entries: Vec<&str> = list.split('、').map(str::trim).collect();
        let commits = entries
            .iter()
            .filter_map(|entry| entry.strip_prefix('`')?.split_once('`'))
            .map(|(hash, _)| hash.to_owned())
            .collect();
        let unreleased = entries.contains(&UNRELEASED);
        found.push(Section {
            title,
            commits,
            unreleased,
        });
    }
    found
}

fn ancestor(root: &Path, commit: &str, base: &str) -> Result<bool> {
    let status = Command::new("git")
        .current_dir(root)
        .args(["merge-base", "--is-ancestor", commit, base])
        .status()
        .context("could not run git merge-base")?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("git merge-base --is-ancestor {commit} {base} returned {status}; is {commit} a commit in HEAD's history?"),
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git").current_dir(root).args(args).output()?;
    if !output.status.success() {
        bail!(
            "git {} returned {}: {}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::{sections, Section};

    const SOURCE: &str = "# 升级指南\n\n| 主题 | 小节 |\n|---|---|\n| a | [旧](#旧) |\n\n## 旧\n\n引入提交：`89abcdef`（2026-10-01）\n\n```text\n## 不是小节\n```\n\n## 新\n\n引入提交：Unreleased、`0123abcd`（2026-10-13）\n";

    #[test]
    fn sections_keep_the_file_order_with_their_commits() {
        assert_eq!(
            sections(SOURCE),
            vec![
                Section {
                    title: "旧".to_owned(),
                    commits: vec!["89abcdef".to_owned()],
                    unreleased: false,
                },
                Section {
                    title: "新".to_owned(),
                    commits: vec!["0123abcd".to_owned()],
                    unreleased: true,
                },
            ]
        );
    }

    #[test]
    fn a_section_without_the_lead_paragraph_is_skipped() {
        assert_eq!(sections("## 空\n\n正文\n"), Vec::<Section>::new());
    }
}
