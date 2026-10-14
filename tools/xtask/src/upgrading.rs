//! `cargo xtask upgrading --since <rev>`：应用固定在旧 rev 时，按 UPGRADING 各小节「引入提交：」列出升级到 HEAD 要处理的小节。
//! 只读不改文件；小节的引入提交里有一项不是 `<rev>` 的祖先（含还没回填的 `Unreleased`）就列出。

use crate::support;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

pub const USAGE: &str = "upgrading --since <rev>";
const UPGRADING: &str = "docs/UPGRADING.md";
const LEAD: &str = "引入提交：";
const MERGED: &str = "并入 ";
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
        "{} {UPGRADING} sections apply when upgrading from {since} to HEAD, in file order; a section merged into another is listed under it:",
        pending.len()
    );
    for line in fold(&pending, &merged(&source)) {
        println!("{line}");
    }
    Ok(())
}

/// 主题表里「已并入 X 的 [y](#y)」与「分别并入 X 与 Z 的 [y](#y)」：y 的迁移步骤在 X 里，键是 y，值是 X 等现行小节。
pub fn merged(source: &str) -> BTreeMap<String, Vec<String>> {
    let mut found = BTreeMap::new();
    let table = source
        .lines()
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| line.starts_with('|'));
    for segment in table.flat_map(|line| line.split(['|', '；'])) {
        let Some((_, rest)) = segment.split_once(MERGED) else {
            continue;
        };
        let Some((targets, links)) = rest.split_once(" 的 ") else {
            continue;
        };
        let targets: Vec<String> = targets
            .split([' ', '、'])
            .filter(|target| !target.is_empty() && *target != "与")
            .map(str::to_owned)
            .collect();
        for stub in links.split("](#").skip(1) {
            let stub = stub.split(')').next().unwrap_or_default();
            found.insert(stub.to_owned(), targets.clone());
        }
    }
    found
}

/// 待处理的小节按文件顺序输出，并入别处的小节缩进列在它并入的第一个待处理小节下；目标都不需要处理时单独列出并注明。
pub fn fold(
    pending: &[(String, Vec<String>)],
    merged: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let listed = |title: &str| pending.iter().any(|(pending, _)| pending == title);
    let home = |title: &str| {
        merged
            .get(title)
            .and_then(|targets| targets.iter().find(|target| listed(target)))
    };
    let mut lines = Vec::new();
    for (title, commits) in pending {
        if home(title).is_some() {
            continue;
        }
        let commits = commits.join(", ");
        match merged.get(title) {
            Some(targets) => lines.push(format!(
                "  - {title} (merged into {}; introduced in {commits})",
                targets.join(", ")
            )),
            None => lines.push(format!("  - {title} (introduced in {commits})")),
        }
        for (stub, stub_commits) in pending.iter().filter(|(stub, _)| home(stub) == Some(title)) {
            lines.push(format!(
                "      merged here: {stub} (introduced in {})",
                stub_commits.join(", ")
            ));
        }
    }
    lines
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
    use super::{fold, merged, sections, Section};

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

    const TABLE: &str = "# 升级指南\n\n| 主题 | 小节 |\n|---|---|\n| a | [csp](#csp)、[events](#events)；已并入 csp 的 [csp-form](#csp-form)；分别并入 events 与 csp 的 [publishing](#publishing) |\n\n## csp\n\n已并入 [other](#other) 的说明在正文里不算。\n";

    fn owned(pairs: &[(&str, &str)]) -> Vec<(String, Vec<String>)> {
        pairs
            .iter()
            .map(|(title, commit)| ((*title).to_owned(), vec![(*commit).to_owned()]))
            .collect()
    }

    #[test]
    fn merged_stubs_are_read_from_the_topic_table_only() {
        let merged = merged(TABLE);
        assert_eq!(merged.len(), 2, "{merged:?}");
        assert_eq!(merged["csp-form"], ["csp"]);
        assert_eq!(merged["publishing"], ["events", "csp"]);
    }

    #[test]
    fn a_stub_folds_under_its_first_pending_section_or_names_where_it_went() {
        let merged = merged(TABLE);
        let pending = owned(&[
            ("csp", "aaaa1111"),
            ("csp-form", "bbbb2222"),
            ("publishing", "Unreleased"),
        ]);
        assert_eq!(
            fold(&pending, &merged),
            [
                "  - csp (introduced in aaaa1111)",
                "      merged here: csp-form (introduced in bbbb2222)",
                "      merged here: publishing (introduced in Unreleased)",
            ]
        );
        let alone = owned(&[("csp-form", "bbbb2222")]);
        assert_eq!(
            fold(&alone, &merged),
            ["  - csp-form (merged into csp; introduced in bbbb2222)"]
        );
    }
}
