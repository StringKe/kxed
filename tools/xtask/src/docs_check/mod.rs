mod alerts;
mod changelog;
mod cluster_keys;
#[cfg(test)]
mod cluster_keys_tests;
mod code_paths;
mod codes;
mod commits;
#[cfg(test)]
mod commits_tests;
mod curl;
mod diagnostics;
mod features;
mod layout;
mod licenses;
mod links;
mod markdown;
mod metrics;
mod patch_markers;
#[cfg(test)]
mod patch_markers_tests;
mod patch_retirement;
mod patches;
#[cfg(test)]
mod references_tests;
mod releasing;
#[cfg(test)]
mod releasing_tests;
mod slug;
mod snippets;
#[cfg(test)]
mod snippets_tests;
mod sources;
#[cfg(test)]
mod sources_tests;
#[cfg(test)]
mod tests;
mod tools;
mod translations;
#[cfg(test)]
mod translations_tests;
mod upgrading;

use crate::support;
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

const LAYOUT: &str = "docs/LAYOUT.md";
/// stdagent 生成物由 `.stdai/standards/` 渲染，只查源；`.stdai/help/` 与上游副本的文档不归本仓库维护。
const SKIPPED_PREFIXES: &[&str] = &[
    "third_party/",
    ".agents/",
    ".claude/",
    ".codex/",
    ".stdai/help/",
];

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let tracked = Tracked::from_git(&root)?;
    let known = features::known(&root)?;
    let failures = check(&root, &tracked, &known)?;
    if failures.is_empty() {
        println!(
            "PASS: {LAYOUT} matches the tree; Markdown links, anchors, repository paths and feature names resolve; the README patch table covers the root manifest; no document outside the history files still mentions a retired patch table, patch marker or removed renamed copy; third_party/README.md lists exactly the crates that reference the patch marker; every third_party copy carries a license text; Rust blocks in docs/*.md (except GUIDE, FLY-GUIDE and UPGRADING) and in crate-directory Markdown are doctest-wired or ignored with a reason; the English README, GUIDE and MODEL match their originals; full-backend curl examples carry authorization; alert counts and tests, breaking-change upgrade links, the commits that introduced each upgrade section, the publish order table, the prerequisite table, metric names and error codes match the code; cited commit hashes are in HEAD's history; the cluster_consistent keys in docs/CONFIGURATION.md match the config_section! registrations; quoted error texts are produced by a tests/ui snapshot or a Rust source line"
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
        failures.extend(patch_retirement::run(root, tracked)?);
    }
    if tracked.is_file(patch_markers::README) {
        failures.extend(patch_markers::run(root, tracked)?);
    }
    failures.extend(licenses::run(root, tracked)?);
    failures.extend(snippets::run(root, tracked)?);
    failures.extend(documents(root, tracked, known)?);
    failures.extend(translations::check(root, tracked)?);
    if tracked.is_file(alerts::README) {
        failures.extend(alerts::check(root, tracked)?);
    }
    if tracked.is_file(changelog::CHANGELOG) {
        failures.extend(changelog::check(&read(root, changelog::CHANGELOG)?));
    }
    if tracked.is_file(upgrading::UPGRADING) {
        failures.extend(upgrading::check(
            &read(root, upgrading::UPGRADING)?,
            upgrading::committed(root)?,
        ));
    }
    failures.extend(releasing::run(root, tracked)?);
    if tracked.is_file(tools::CONTRIBUTING) {
        let names: Vec<&str> = crate::doctor::TOOLS.iter().map(|tool| tool.name).collect();
        failures.extend(tools::check(&read(root, tools::CONTRIBUTING)?, &names));
    }
    failures.extend(error_codes(root, tracked)?);
    if tracked.is_file(cluster_keys::CONFIGURATION) {
        failures.extend(cluster_keys(root, tracked)?);
    }
    Ok(failures)
}

/// 逐篇 Markdown 运行的规则。
fn documents(root: &Path, tracked: &Tracked, known: &BTreeSet<String>) -> Result<Vec<String>> {
    let readers_projects = readers_projects();
    let produced = sources::words(root, tracked, &[metrics::PREFIX])?;
    let table = match tracked.is_file(metrics::DESIGN) {
        true => metrics::design_table(&read(root, metrics::DESIGN)?),
        false => BTreeSet::new(),
    };
    let mut failures = Vec::new();
    let public = match tracked.is_file(curl::FULL_BACKEND) {
        true => curl::public_paths(&read(root, curl::FULL_BACKEND)?).unwrap_or_else(|problem| {
            failures.push(problem);
            Vec::new()
        }),
        false => Vec::new(),
    };
    let mut anchors = links::Anchors::default();
    let mut hashes = Vec::new();
    let errors = diagnostics::haystack(root, tracked)?;
    for document in tracked.markdown() {
        let source = read(root, document)?;
        if !commits::skipped(document) {
            let found = commits::candidates(&source).into_iter();
            hashes.extend(found.map(|(line, hash)| (document.to_owned(), line, hash)));
            failures.extend(diagnostics::check(document, &source, &errors));
        }
        failures.extend(links::check(
            root,
            document,
            &source,
            tracked,
            &mut anchors,
        )?);
        failures.extend(features::check(document, &source, known));
        if !code_paths::skipped(document, &readers_projects) {
            failures.extend(code_paths::check(document, &source, tracked));
        }
        if !metrics::skipped(document) {
            failures.extend(metrics::check(document, &source, &produced, &table));
        }
        if curl::applies(document, &source) {
            failures.extend(curl::check(document, &source, &public));
        }
    }
    let unique = hashes.iter().map(|(_, _, hash)| hash.clone()).collect();
    failures.extend(commits::check(&hashes, &commits::resolve(root, &unique)?));
    Ok(failures)
}

fn cluster_keys(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    let mut registered = BTreeSet::new();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        match cluster_keys::registered(path, &read(root, path)?) {
            Ok(keys) => registered.extend(keys),
            Err(problem) => failures.push(problem),
        }
    }
    let source = read(root, cluster_keys::CONFIGURATION)?;
    failures.extend(cluster_keys::check(&source, &registered));
    Ok(failures)
}

/// 教程里的文件路径属于读者自己的工程，由 guide-check 重建验证，不按仓库树解析。
fn readers_projects() -> Vec<&'static str> {
    let guides = crate::guide_check::GUIDES
        .iter()
        .map(|(_, document)| *document);
    let translated = translations::PAIRS
        .iter()
        .filter(|(original, _)| {
            crate::guide_check::GUIDES
                .iter()
                .any(|(_, guide)| guide == original)
        })
        .map(|(_, english)| *english);
    guides.chain(translated).collect()
}

fn error_codes(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let present: Vec<&str> = codes::DOCUMENTS
        .iter()
        .copied()
        .filter(|document| tracked.is_file(document))
        .collect();
    if present.is_empty() {
        return Ok(Vec::new());
    }
    let mut failures = Vec::new();
    let mut produced = BTreeSet::new();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        let source = read(root, path)?;
        if codes::is_source(&source) {
            produced.extend(codes::codes(&source));
        }
    }
    let documents = present
        .iter()
        .map(|document| Ok((*document, read(root, document)?)))
        .collect::<Result<Vec<_>>>()?;
    failures.extend(codes::check(
        &produced,
        &documents,
        &sources::words(root, tracked, codes::PREFIXES)?,
    ));
    Ok(failures)
}

pub fn read(root: &Path, relative: &str) -> Result<String> {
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
