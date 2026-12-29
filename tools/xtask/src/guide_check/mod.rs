//! 把上手教程里的代码按句式重建成独立工程并编译，证明只读文档就能写出能编译的应用；
//! 每个二级标题结束时自洽的中间工程也编译一次，读者停在任何一节都能跑起来。
//! 带验证块的节还会构建并启动工程，执行教程里的命令，输出与教程写的预期输出不一致即失败；含测试模块的工程再跑一次 `cargo test`。

mod address;
pub(crate) mod catalog;
#[cfg(test)]
mod catalog_tests;
mod dependency;
#[cfg(test)]
mod dependency_tests;
mod expect;
mod manifest;
mod parse;
mod runner;
mod script;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{Context, Result, bail};
use catalog::Guide;
use script::Step;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "guide-check [--only <guide path>]...";

/// 一次构建：工程文件，以及要在这份工程上运行的各节验证。
struct Stage {
    label: String,
    files: BTreeMap<String, String>,
    checks: Vec<Check>,
}

struct Check {
    number: usize,
    heading: String,
    steps: Vec<Step>,
}

pub fn run_all() -> Result<()> {
    run(Vec::new())
}

pub fn run(args: Vec<String>) -> Result<()> {
    let root = support::workspace_root();
    let base = support::target_directory(&root)?.join("guide-check");
    let root_manifest = read(&root.join("Cargo.toml"))?;
    let (readme_manifest, _) =
        crate::readme_consumer::quick_start(&read(&root.join("README.md"))?)?;
    let cargo_target = base.join("cargo-target");
    let all = catalog::guides(guide_dir_listing(&root)?.iter().map(String::as_str))?;
    let selected = catalog::select(all.clone(), &args)?;
    let mut planned = Vec::new();
    for guide in all {
        let markdown = guide_source(&root, &guide.document)?;
        let stages = plan(&guide.document, &markdown)
            .with_context(|| format!("parse {}", guide.document))?;
        planned.push((guide, stages));
    }
    unique_packages(&planned)?;
    planned.retain(|(guide, _)| selected.contains(guide));
    check_dependencies(&planned, &readme_manifest)?;
    for (Guide { name, document }, stages) in planned {
        let project = base.join(&name);
        for stage in stages {
            println!("guide-check: {}", stage.label);
            let verb = if stage.checks.is_empty() {
                "check"
            } else {
                "build"
            };
            let binary = cargo_target.join("debug").join(package_name(&stage.files)?);
            let tested = has_tests(&stage.files);
            write_project(&root, &root_manifest, stage.files, &project)
                .with_context(|| format!("write the project of {}", stage.label))?;
            support::run(&mut stage_command(&project, &cargo_target, verb))
                .with_context(|| format!("{} does not compile", stage.label))?;
            if tested {
                println!("guide-check: cargo test {}", stage.label);
                support::run(&mut test_command(&project, &cargo_target))
                    .with_context(|| format!("the tests of {} fail", stage.label))?;
            }
            for check in stage.checks {
                println!("guide-check: verify {document} `## {}`", check.heading);
                let section = runner::Section {
                    binary: &binary,
                    project: &project,
                    cargo_target: &cargo_target,
                    logs: base
                        .join("logs")
                        .join(&name)
                        .join(format!("section-{:02}", check.number)),
                };
                runner::run(&section, &check.steps).with_context(|| {
                    format!(
                        "{document} `## {}` does not behave as written",
                        check.heading
                    )
                })?;
            }
        }
    }
    Ok(())
}

/// 复制来的根 lock 必然要增删条目（新增本工程、去掉其他 workspace 成员），`--locked` 会拒绝；
/// `--offline` 让 cargo 沿用 lock 中已有的版本且无法取到 lock 之外的新包；`--all-targets` 连同教程的 `#[cfg(test)]` 测试一起编译。
fn stage_command(project: &Path, cargo_target: &Path, verb: &str) -> Command {
    let mut command = support::standalone_cargo(project, cargo_target);
    command.args([verb, "--offline", "--all-targets"]);
    command
}

/// 教程让读者运行 `cargo test`，这里照做；外层 shell 的 `KXED*` 变量会改写测试配置，先清掉。
fn test_command(project: &Path, cargo_target: &Path) -> Command {
    let mut command = support::standalone_cargo(project, cargo_target);
    command.args(["test", "--offline"]);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("KXED") {
            command.env_remove(key);
        }
    }
    command
}

fn has_tests(files: &BTreeMap<String, String>) -> bool {
    files
        .iter()
        .any(|(path, content)| path.ends_with(".rs") && content.contains("#[cfg(test)]"))
}

/// 构建前先核对每份工程的 kxed 依赖写法，问题一次报全。
fn check_dependencies(guides: &[(Guide, Vec<Stage>)], readme_manifest: &str) -> Result<()> {
    let mut failures = Vec::new();
    for (_, stages) in guides {
        let mut seen = BTreeSet::new();
        for stage in stages {
            let Some(manifest) = stage.files.get("Cargo.toml") else {
                continue;
            };
            if seen.insert(manifest) {
                failures.extend(
                    dependency::check(manifest, readme_manifest)
                        .into_iter()
                        .map(|problem| format!("{}: {problem}", stage.label)),
                );
            }
        }
    }
    for failure in &failures {
        eprintln!("FAIL: {failure}");
    }
    if !failures.is_empty() {
        bail!(
            "{} guide Cargo.toml problems; the guides must use the README quick start dependency form",
            failures.len()
        );
    }
    Ok(())
}

/// 各工程共用一个 `CARGO_TARGET_DIR`，同名 package 会互相覆盖二进制，验证就跑在别篇的程序上。
fn unique_packages(guides: &[(Guide, Vec<Stage>)]) -> Result<()> {
    let failures = shared_packages(guides)?;
    for failure in &failures {
        eprintln!("FAIL: {failure}");
    }
    if !failures.is_empty() {
        bail!(
            "{} guides reuse another guide's package name",
            failures.len()
        );
    }
    Ok(())
}

fn shared_packages(guides: &[(Guide, Vec<Stage>)]) -> Result<Vec<String>> {
    let mut owners: BTreeMap<String, &str> = BTreeMap::new();
    let mut failures = Vec::new();
    for (guide, stages) in guides {
        let names: BTreeSet<String> = stages
            .iter()
            .map(|stage| package_name(&stage.files))
            .collect::<Result<_>>()?;
        for name in names {
            match owners.get(&name) {
                Some(owner) => failures.push(format!("{owner} and {} both use package name `{name}`; give each guide its own `[package] name`", guide.document)),
                None => {
                    owners.insert(name, &guide.document);
                }
            }
        }
    }
    Ok(failures)
}

/// 首篇与续篇拼成一份正文。
// shortcut: 解析错误里的行号与文件名按拼接后的首篇计，续篇多到难以定位时改为按文件分别解析。
fn guide_source(root: &Path, document: &str) -> Result<String> {
    let mut source = read(&root.join(document))?;
    for (first, sequel) in catalog::SEQUELS {
        if *first == document {
            source.push('\n');
            source.push_str(&read(&root.join(sequel))?);
        }
    }
    Ok(source)
}

fn guide_dir_listing(root: &Path) -> Result<Vec<String>> {
    let directory = root.join(catalog::GUIDE_DIR);
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for entry in
        fs::read_dir(&directory).with_context(|| format!("read {}", directory.display()))?
    {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let file = entry.file_name();
            paths.push(format!("{}/{}", catalog::GUIDE_DIR, file.to_string_lossy()));
        }
    }
    Ok(paths)
}

/// 一节的验证跑在该节结束后第一个自洽的工程上：中间节只写片段时，要到后面给出完整文件的那一节才能运行。
fn plan(document: &str, markdown: &str) -> Result<Vec<Stage>> {
    let (last, sections) = parse::parse_sections(markdown)?;
    let scripts = script::parse(markdown)?;
    let headings = |names: Vec<&String>| names.into_iter().cloned().collect::<Vec<_>>();
    if headings(sections.iter().map(|section| &section.heading).collect())
        != headings(scripts.iter().map(|script| &script.heading).collect())
    {
        bail!("the code parser and the verification parser disagree on `## ` headings");
    }
    let mut stages: Vec<Stage> = Vec::new();
    let mut pending = Vec::new();
    for (index, (section, script)) in sections.into_iter().zip(scripts).enumerate() {
        if !script.steps.is_empty() {
            pending.push(Check {
                number: index + 1,
                heading: script.heading,
                steps: script.steps,
            });
        }
        if let Some(files) = section.files {
            let label = format!("{document} at the end of `## {}`", section.heading);
            push_stage(&mut stages, label, files, &mut pending);
        }
    }
    push_stage(&mut stages, document.to_owned(), last, &mut pending);
    Ok(stages)
}

fn push_stage(
    stages: &mut Vec<Stage>,
    label: String,
    files: BTreeMap<String, String>,
    pending: &mut Vec<Check>,
) {
    match stages.last_mut() {
        Some(stage) if stage.files == files => stage.checks.append(pending),
        _ => stages.push(Stage {
            label,
            files,
            checks: std::mem::take(pending),
        }),
    }
}

fn package_name(files: &BTreeMap<String, String>) -> Result<String> {
    let manifest = files
        .get("Cargo.toml")
        .context("guide without Cargo.toml")?;
    manifest
        .lines()
        .skip_while(|line| line.trim() != "[package]")
        .find_map(|line| {
            let value = line.trim().strip_prefix("name")?.trim().strip_prefix('=')?;
            Some(value.trim().trim_matches('"').to_owned())
        })
        .context("guide Cargo.toml has no [package] name")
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

/// 删除不在当前教程文件集合中的残留文件与空目录，包括上一节验证留下的数据库与配置文件。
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
