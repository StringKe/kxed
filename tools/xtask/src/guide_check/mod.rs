//! 把上手教程里的代码按句式重建成独立工程并编译，证明只读文档就能写出能编译的应用。

mod manifest;
mod parse;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{Context, Result};
use std::fs;
use std::path::Path;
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
        println!("guide-check: {document}");
        let project = base.join(name);
        write_project(&root, &root_manifest, document, &project)?;
        // 复制来的根 lock 必然要增删条目（新增本工程、去掉其他 workspace 成员），`--locked` 会拒绝；
        // `--offline` 让 cargo 沿用 lock 中已有的版本且无法取到 lock 之外的新包。
        let mut command = Command::new("cargo");
        command
            .current_dir(&project)
            .env("CARGO_TARGET_DIR", base.join("cargo-target"))
            .args(["check", "--offline"]);
        support::run(&mut command).with_context(|| format!("{document} does not compile"))?;
    }
    Ok(())
}

fn write_project(root: &Path, root_manifest: &str, document: &str, project: &Path) -> Result<()> {
    let markdown = read(&root.join(document))?;
    let mut files = parse::parse(&markdown).with_context(|| format!("parse {document}"))?;
    let manifest = files
        .get("Cargo.toml")
        .context("guide without Cargo.toml")?;
    let rewritten = manifest::rewrite(manifest, &root.join("crates/kxed"), root_manifest, root)
        .with_context(|| format!("rewrite the Cargo.toml of {document}"))?;
    files.insert("Cargo.toml".to_owned(), rewritten);
    if project.exists() {
        fs::remove_dir_all(project).with_context(|| format!("clear {}", project.display()))?;
    }
    for (path, content) in &files {
        let target = project.join(path);
        let parent = target.parent().context("project file without parent")?;
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        fs::write(&target, content).with_context(|| format!("write {}", target.display()))?;
    }
    let lock = project.join("Cargo.lock");
    fs::copy(root.join("Cargo.lock"), &lock)
        .with_context(|| format!("write {}", lock.display()))?;
    Ok(())
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
}
