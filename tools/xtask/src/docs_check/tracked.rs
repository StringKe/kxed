use crate::support;
use anyhow::{Context, Result};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// stdagent 生成物由 `.stdai/standards/` 渲染，只查源；`.stdai/help/` 不归本仓库维护。
const SKIPPED_PREFIXES: &[&str] = &[".agents/", ".claude/", ".codex/", ".stdai/help/"];
/// 上游副本的文档不归本仓库维护；`third_party/README.md` 这类直接位于该目录的说明归本仓库，照常检查。
const COPIES: &str = "third_party/";

/// git 视角下的文件集合：只认已跟踪或未忽略的文件，`target/` 等本地产物不算存在。
pub struct Tracked {
    files: BTreeSet<String>,
    dirs: BTreeSet<String>,
    dir_names: BTreeSet<String>,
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
        let dir_names = dirs
            .iter()
            .filter_map(|dir| dir.rsplit('/').next())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        Self {
            files,
            dirs,
            dir_names,
        }
    }

    pub(super) fn from_git(root: &Path) -> Result<Self> {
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

    /// 仓库任一层级有叫 `name` 的目录。
    pub fn has_dir_named(&self, name: &str) -> bool {
        self.dir_names.contains(name)
    }

    /// `dir` 的直接子目录名（不含隐藏目录）；`dir` 为空串表示仓库根。
    pub fn child_dirs(&self, dir: &str) -> Vec<String> {
        children(self.dirs.iter(), dir)
            .filter(|name| !name.starts_with('.'))
            .collect()
    }

    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(String::as_str)
    }

    /// `dir` 下直接文件的文件名。
    pub fn files_in(&self, dir: &str) -> Vec<String> {
        children(self.files.iter(), dir).collect()
    }

    pub fn rust_files(&self, dir: &str) -> Vec<String> {
        children(self.files.iter(), dir)
            .filter(|name| name.ends_with(".rs"))
            .collect()
    }

    pub(super) fn markdown(&self) -> impl Iterator<Item = &str> {
        self.files
            .iter()
            .map(String::as_str)
            .filter(|path| path.ends_with(".md"))
            .filter(|path| is_authored(path))
    }
}

/// 本仓库维护的文件：不在 agent 生成目录与上游副本里。
pub(super) fn is_authored(path: &str) -> bool {
    !SKIPPED_PREFIXES
        .iter()
        .any(|prefix| path.starts_with(prefix))
        && !in_copy(path)
}

fn in_copy(path: &str) -> bool {
    path.strip_prefix(COPIES)
        .is_some_and(|rest| rest.contains('/'))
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
