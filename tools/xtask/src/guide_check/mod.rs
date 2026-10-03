//! 把上手教程里的代码按句式重建成独立工程并编译，证明只读文档就能写出能编译的应用；
//! 每个二级标题结束时自洽的中间工程也编译一次，读者停在任何一节都能跑起来。

mod manifest;
mod parse;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// （工程目录名, 教程路径）。工程目录名同时是 `target/guide-check/` 下的子目录。
const GUIDES: &[(&str, &str)] = &[
    ("guide", "docs/GUIDE.md"),
    ("fly-guide", "docs/FLY-GUIDE.md"),
];

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let base = support::target_directory(&root)?.join("guide-check");
    let root_manifest = read(&root.join("Cargo.toml"))?;
    for (name, document) in GUIDES {
        let markdown = read(&root.join(document))?;
        let (last, sections) =
            parse::parse_sections(&markdown).with_context(|| format!("parse {document}"))?;
        let project = base.join(name);
        let stages = sections
            .into_iter()
            .map(|section| {
                (
                    format!("{document} at the end of `## {}`", section.heading),
                    section.files,
                )
            })
            .chain([(document.to_string(), last)]);
        for (stage, files) in stages {
            println!("guide-check: {stage}");
            write_project(&root, &root_manifest, files, &project)
                .with_context(|| format!("write the project of {stage}"))?;
            // 复制来的根 lock 必然要增删条目（新增本工程、去掉其他 workspace 成员），`--locked` 会拒绝；
            // `--offline` 让 cargo 沿用 lock 中已有的版本且无法取到 lock 之外的新包。
            let mut command = Command::new("cargo");
            command
                .current_dir(&project)
                .env("CARGO_TARGET_DIR", base.join("cargo-target"))
                .args(["check", "--offline"]);
            support::run(&mut command).with_context(|| format!("{stage} does not compile"))?;
        }
    }
    Ok(())
}

fn write_project(
    root: &Path,
    root_manifest: &str,
    mut files: BTreeMap<String, String>,
    project: &Path,
) -> Result<()> {
    let manifest = files
        .get("Cargo.toml")
        .context("guide without Cargo.toml")?;
    let rewritten = manifest::rewrite(manifest, &root.join("crates/kxed"), root_manifest, root)
        .context("rewrite the guide Cargo.toml")?;
    files.insert("Cargo.toml".to_owned(), rewritten);
    let lock = project.join("Cargo.lock");
    let wanted: BTreeSet<PathBuf> = files
        .keys()
        .map(|path| project.join(path))
        .chain([lock.clone()])
        .collect();
    if project.exists() {
        remove_stale(project, &wanted)?;
    }
    // 内容不变的文件保留原 mtime，教程与 kxed 都没改时 `cargo check` 是 fresh no-op。
    for (path, content) in &files {
        let target = project.join(path);
        if fs::read(&target).is_ok_and(|existing| existing == content.as_bytes()) {
            continue;
        }
        let parent = target.parent().context("project file without parent")?;
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        fs::write(&target, content).with_context(|| format!("write {}", target.display()))?;
    }
    fs::copy(root.join("Cargo.lock"), &lock)
        .with_context(|| format!("write {}", lock.display()))?;
    Ok(())
}

/// 删除上一轮生成、本轮教程已不再产出的文件与空目录。
fn remove_stale(directory: &Path, wanted: &BTreeSet<PathBuf>) -> Result<()> {
    let entries =
        fs::read_dir(directory).with_context(|| format!("read {}", directory.display()))?;
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            remove_stale(&path, wanted)?;
            if fs::read_dir(&path)?.next().is_none() {
                fs::remove_dir(&path).with_context(|| format!("remove {}", path.display()))?;
            }
        } else if !wanted.contains(&path) {
            fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
        }
    }
    Ok(())
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
}
