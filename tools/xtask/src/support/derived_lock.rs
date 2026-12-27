use crate::support;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

pub struct Spec {
    pub manifest: &'static str,
    pub lock_path: &'static str,
    pub refresh_command: &'static str,
}

pub fn derive(spec: &Spec, load_derived: impl FnOnce(&Path) -> Result<Value>) -> Result<()> {
    let root = support::workspace_root();
    let lock = root.join(spec.lock_path);
    fs::copy(root.join("Cargo.lock"), &lock)
        .with_context(|| format!("could not write {}", lock.display()))?;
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
                spec.manifest,
            ]),
    )?;
    check(spec, load_derived)
}

pub fn check(spec: &Spec, load_derived: impl FnOnce(&Path) -> Result<Value>) -> Result<()> {
    let root = support::workspace_root();
    let shared = support::metadata(&root, None)?;
    let derived = load_derived(&root)?;
    let problems = drift(&shared, &derived)?;
    if !problems.is_empty() {
        bail!(
            "{} diverges from Cargo.lock; run `{}`:\n{}",
            spec.lock_path,
            spec.refresh_command,
            problems.join("\n")
        );
    }
    println!(
        "{} is current and every package shared with Cargo.lock has the same version and source",
        spec.lock_path
    );
    Ok(())
}

/// 派生侧每个包若在根锁里有同名、同 semver 兼容段的条目，版本与来源（含 registry 与 path patch 区分）必须完全一致；根锁没有同兼容段的包是派生侧独有依赖，放行。
pub fn drift(shared: &Value, derived: &Value) -> Result<Vec<String>> {
    let mut known: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (name, version, source) in packages(shared)? {
        known.entry(name).or_default().push((version, source));
    }
    let mut problems = Vec::new();
    for (name, version, source) in packages(derived)? {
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

/// cargo 对同一来源的同一兼容段只锁一个版本：`1.x` 按 major，`0.y` 按 minor，`0.0.z` 按 patch。
pub fn compat_class(version: &str) -> String {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let parts: Vec<&str> = core.split('.').collect();
    match parts.as_slice() {
        [major, ..] if *major != "0" => (*major).to_string(),
        ["0", minor, ..] if *minor != "0" => format!("0.{minor}"),
        _ => core.to_string(),
    }
}
