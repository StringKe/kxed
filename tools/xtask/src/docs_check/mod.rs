mod features;
mod layout;
mod links;
mod patches;
mod slug;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

const LAYOUT: &str = "docs/LAYOUT.md";
/// stdagent 生成物与其源按各自工具解析路径，上游副本的文档不归本仓库维护。
const SKIPPED_PREFIXES: &[&str] = &["third_party/", ".agents/", ".claude/", ".codex/", ".stdai/"];

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let tracked = Tracked::from_git(&root)?;
    let known = features::known(&root)?;
    let failures = check(&root, &tracked, &known)?;
    if failures.is_empty() {
        println!(
            "PASS: {LAYOUT} matches the tree, every relative Markdown link and anchor resolves, the README patch table covers the root manifest and every documented feature exists"
        );
        return Ok(());
    }
    for failure in &failures {
        eprintln!("FAIL: {failure}");
    }
    bail!("docs check found {} problems", failures.len())
}

fn check(root: &Path, tracked: &Tracked, known: &BTreeSet<String>) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    if tracked.is_file(LAYOUT) {
        let source = read(root, LAYOUT)?;
        failures.extend(layout::check(LAYOUT, &source, tracked));
    }
    if tracked.is_file(patches::MANIFEST) && tracked.is_file(patches::README) {
        failures.extend(patches::check(
            &read(root, patches::MANIFEST)?,
            &read(root, patches::README)?,
        ));
    }
    let mut anchors = links::Anchors::default();
    for document in tracked.markdown() {
        let source = read(root, document)?;
        failures.extend(links::check(
            root,
            document,
            &source,
            tracked,
            &mut anchors,
        )?);
        failures.extend(features::check(document, &source, known));
    }
    Ok(failures)
}

fn read(root: &Path, relative: &str) -> Result<String> {
    std::fs::read_to_string(root.join(relative))
        .with_context(|| format!("could not read {relative}"))
}

/// git 视角下的文件集合：只认已跟踪或未忽略的文件，`target/` 等本地产物不算存在。
pub struct Tracked {
    files: BTreeSet<String>,
    dirs: BTreeSet<String>,
}

impl Tracked {
    pub fn new(files: impl IntoIterator<Item = String>) -> Self {
        let files: BTreeSet<String> = files.into_iter().collect();
        let mut dirs = BTreeSet::from([String::new()]);
        for file in &files {
            let mut current = file.as_str();
            while let Some((parent, _)) = current.rsplit_once('/') {
                dirs.insert(parent.to_string());
                current = parent;
            }
        }
        Self { files, dirs }
    }

    fn from_git(root: &Path) -> Result<Self> {
        let output = support::output(
            Command::new("git")
                .args([
                    "ls-files",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                    "-z",
                ])
                .current_dir(root),
        )?;
        let mut files = Vec::new();
        for name in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
        {
            let name = std::str::from_utf8(name).context("git returned a non-UTF-8 path")?;
            if root.join(name).is_file() {
                files.push(name.to_string());
            }
        }
        Ok(Self::new(files))
    }

    pub fn is_file(&self, path: &str) -> bool {
        self.files.contains(path)
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.dirs.contains(path.trim_end_matches('/'))
    }

    /// `dir` 的直接子目录名（不含隐藏目录）；`dir` 为空串表示仓库根。
    pub fn child_dirs(&self, dir: &str) -> Vec<String> {
        children(self.dirs.iter(), dir)
            .filter(|name| !name.starts_with('.'))
            .collect()
    }

    pub fn rust_files(&self, dir: &str) -> Vec<String> {
        children(self.files.iter(), dir)
            .filter(|name| name.ends_with(".rs"))
            .collect()
    }

    fn markdown(&self) -> impl Iterator<Item = &str> {
        self.files
            .iter()
            .map(String::as_str)
            .filter(|path| path.ends_with(".md"))
            .filter(|path| {
                !SKIPPED_PREFIXES
                    .iter()
                    .any(|prefix| path.starts_with(prefix))
            })
    }
}

fn children<'a>(
    paths: impl Iterator<Item = &'a String> + 'a,
    dir: &'a str,
) -> impl Iterator<Item = String> + 'a {
    paths.filter_map(move |path| {
        let rest = if dir.is_empty() {
            path.as_str()
        } else {
            path.strip_prefix(dir)?.strip_prefix('/')?
        };
        (!rest.is_empty() && !rest.contains('/')).then(|| rest.to_string())
    })
}

/// 把 `base` 目录下的相对路径规范成仓库相对路径；越过仓库根返回 None。
pub fn join(base: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}
