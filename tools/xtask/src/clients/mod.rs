//! `clients/` 独立 workspace 管理：锁从根锁派生、防呆预检、格式/clippy/测试/advisory 检查与 tauri/webview 打包签名脚手架。

pub mod hardened;
pub mod package;
pub mod preflight;

use crate::support;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::process::{Command, Stdio};

pub const USAGE: &str = "clients lock | check | preflight <config-or-dist> | tauri <package|sign> [--dry-run] | webview <package|sign> [--dry-run]";
const MANIFEST: &str = "clients/Cargo.toml";

pub fn run(args: Vec<String>) -> Result<()> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["lock"] => lock(),
        ["check"] => check(),
        ["preflight", path] => preflight::run_path(std::path::Path::new(path)),
        ["tauri", sub @ ..] => package::run_tauri(sub),
        ["webview", sub @ ..] => package::run_webview(sub),
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

pub fn lock() -> Result<()> {
    let root = support::workspace_root();
    let lock_path = root.join("clients/Cargo.lock");
    fs::copy(root.join("Cargo.lock"), &lock_path)
        .with_context(|| format!("could not write {}", lock_path.display()))?;
    support::run(
        Command::new("cargo")
            .current_dir(&root)
            .stdout(Stdio::null())
            .args([
                "metadata",
                "--all-features",
                "--format-version",
                "1",
                "--manifest-path",
                MANIFEST,
            ]),
    )?;
    lock_current()
}

pub fn lock_current() -> Result<()> {
    let root = support::workspace_root();
    let shared = support::metadata(&root, None)?;
    let clients = support::metadata(&root, Some(MANIFEST))
        .context("clients/Cargo.lock is missing or stale; run `cargo xtask clients lock`")?;
    let problems = drift(&shared, &clients)?;
    if !problems.is_empty() {
        bail!(
            "clients/Cargo.lock diverges from Cargo.lock; run `cargo xtask clients lock`:\n{}",
            problems.join("\n")
        );
    }
    println!(
        "clients/Cargo.lock is current and every package shared with Cargo.lock has the same version and source"
    );
    Ok(())
}

fn drift(shared: &Value, clients: &Value) -> Result<Vec<String>> {
    let mut known: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (name, version, source) in packages(shared)? {
        known.entry(name).or_default().push((version, source));
    }
    let mut problems = Vec::new();
    for (name, version, source) in packages(clients)? {
        let class = compat_class(version);
        let candidates: Vec<&(&str, &str)> = known
            .get(name)
            .into_iter()
            .flatten()
            .filter(|(other, _)| compat_class(other) == class)
            .collect();
        if candidates.is_empty() || candidates.contains(&&(version, source)) {
            continue;
        }
        let expected: Vec<String> = candidates
            .iter()
            .map(|(version, source)| format!("{version} ({source})"))
            .collect();
        problems.push(format!(
            "  {name} {version} ({source}); Cargo.lock has {}",
            expected.join(", ")
        ));
    }
    Ok(problems)
}

fn packages(metadata: &Value) -> Result<Vec<(&str, &str, &str)>> {
    metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
        .iter()
        .map(|package| {
            let name = package["name"].as_str().context("package without name")?;
            let version = package["version"]
                .as_str()
                .context("package without version")?;
            Ok((name, version, package["source"].as_str().unwrap_or("path")))
        })
        .collect()
}

fn compat_class(version: &str) -> String {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let parts: Vec<&str> = core.split('.').collect();
    match parts.as_slice() {
        [major, ..] if *major != "0" => (*major).to_string(),
        ["0", minor, ..] if *minor != "0" => format!("0.{minor}"),
        _ => core.to_string(),
    }
}

pub fn check() -> Result<()> {
    lock_current()?;
    let root = support::workspace_root();
    for args in commands() {
        support::run(
            Command::new("cargo")
                .current_dir(root.join("clients"))
                .env("CARGO_INCREMENTAL", "0")
                .args(args),
        )?;
    }
    Ok(())
}

pub fn commands() -> [&'static [&'static str]; 4] {
    [
        &["fmt", "--all", "--", "--check"],
        &[
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        &["test", "--locked", "--workspace"],
        &["deny", "--locked", "check", "licenses"],
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn clients_check_covers_format_clippy_tests_and_deny() {
        let cmds = super::commands();
        assert_eq!(cmds.map(|args| args[0]), ["fmt", "clippy", "test", "deny"]);
        assert!(cmds.iter().all(|args| !args.contains(&"--ignore")));
    }
}
