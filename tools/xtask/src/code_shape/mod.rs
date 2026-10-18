mod comments;
mod copies;
mod css_calc;
mod css_tokens;
mod layout;
mod limits;
pub(crate) mod naming;
mod waits;

use crate::support;
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_FILE_LINES: usize = 350;
const MAX_COMMENT_LINES: usize = 3;
const SOURCE_SUFFIXES: &[&str] = &[
    "c", "cc", "cpp", "css", "cjs", "cts", "env", "go", "h", "hpp", "java", "js", "jsx", "json",
    "kt", "less", "lua", "mjs", "mts", "py", "rb", "rs", "scss", "sh", "swift", "toml", "ts",
    "tsx", "yaml", "yml", "conf", "service",
];
const SOURCE_NAMES: &[&str] = &[
    ".dockerignore",
    "Caddyfile",
    "Containerfile",
    "Dockerfile",
    "Justfile",
    "Makefile",
];
const GENERATED_NAMES: &[&str] = &["npm-shrinkwrap.json", "package-lock.json", "pnpm-lock.yaml"];
/// 打过补丁的上游 crate 与 vendor 的浏览器构建保持上游原样，形状由上游维护；
/// vendor 文件逐字节等于上游发布物，校验值记在同目录 README。
const THIRD_PARTY: &str = "third_party/";
const VENDORED_ASSETS: &str = "/assets/vendor/";

pub fn run(args: Vec<String>) -> Result<()> {
    validate_args(&args)?;
    let root = support::workspace_root();
    let files = repository_files(&root)?;
    let mut failures = Vec::new();
    for path in &files {
        failures.extend(audit_path(path)?);
    }
    let names: Vec<String> = files
        .iter()
        .filter_map(|path| path.strip_prefix(&root).ok())
        .filter_map(|path| path.to_str().map(str::to_owned))
        .collect();
    failures.extend(layout::paired_failures(&names));
    failures.extend(naming::path_failures(&names));
    failures.extend(copies::failures(&root));
    if failures.is_empty() {
        println!(
            "PASS: {} code files are <= {MAX_FILE_LINES} lines, comment blocks are <= {MAX_COMMENT_LINES} lines, modules with submodules use mod.rs, #[path] keeps module names, shared test limits are not copied, tests do not wait under literal durations, facade/xtask copies are byte-identical, names follow docs/NAMING.md and Livecell CSS reads design tokens",
            files.len()
        );
        return Ok(());
    }
    for failure in failures {
        eprintln!("FAIL: {failure}");
    }
    anyhow::bail!("code shape contract failed")
}

fn validate_args(args: &[String]) -> Result<()> {
    if args.is_empty() {
        return Ok(());
    }
    bail!("code-shape accepts no arguments")
}

fn repository_files(root: &Path) -> Result<Vec<PathBuf>> {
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
    let names = output.stdout.split(|byte| *byte == 0);
    let mut files = Vec::new();
    for name in names.filter(|name| !name.is_empty()) {
        let name = std::str::from_utf8(name).context("git returned a non-UTF-8 path")?;
        let path = root.join(Path::new(name));
        if is_owned(name) && path.is_file() && is_source_file(&path) {
            files.push(path);
        }
    }
    Ok(files)
}

fn is_owned(name: &str) -> bool {
    !name.starts_with(THIRD_PARTY) && !name.contains(VENDORED_ASSETS)
}

fn is_source_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if GENERATED_NAMES.contains(&name) {
        return false;
    }
    if SOURCE_NAMES.contains(&name)
        || name.starts_with("Containerfile.")
        || name.starts_with("Dockerfile.")
    {
        return true;
    }
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        return SOURCE_SUFFIXES.contains(&extension);
    }
    let Ok(mut source) = File::open(path) else {
        return false;
    };
    let mut prefix = [0_u8; 256];
    let Ok(length) = source.read(&mut prefix) else {
        return false;
    };
    prefix[..length].starts_with(b"#!")
}

fn audit_path(path: &Path) -> Result<Vec<String>> {
    let source = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?;
    let lines: Vec<_> = source.lines().collect();
    let shown = path
        .strip_prefix(support::workspace_root())
        .unwrap_or(path)
        .to_path_buf();
    let mut failures = Vec::new();
    if lines.len() > MAX_FILE_LINES {
        failures.push(format!(
            "{}:1: code file has {} lines",
            shown.display(),
            lines.len()
        ));
    }
    failures.extend(comments::failures(&shown, &lines, MAX_COMMENT_LINES));
    failures.extend(limits::failures(&shown, &lines));
    failures.extend(waits::failures(&shown, &lines));
    failures.extend(css_tokens::failures(&shown, &lines));
    failures.extend(layout::renamed_path_modules(&shown, &lines));
    failures.extend(naming::file_failures(&shown, &lines));
    Ok(failures)
}

#[cfg(test)]
mod copies_tests;
#[cfg(test)]
mod css_calc_tests;
#[cfg(test)]
mod css_tokens_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod waits_tests;
