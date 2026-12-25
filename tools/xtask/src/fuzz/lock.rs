use super::{MANIFEST, fuzz_metadata};
use crate::support;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::process::{Command, Stdio};

/// 从根锁复制后让 cargo 只补 fuzz 独有的包并删掉未用条目，共有包沿用根锁版本。
pub(super) fn derive() -> Result<()> {
    let root = support::workspace_root();
    let lock = root.join("fuzz/Cargo.lock");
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
                MANIFEST,
            ]),
    )?;
    check()
}

pub(super) fn check() -> Result<()> {
    let root = support::workspace_root();
    let shared = support::metadata(&root, None)?;
    let fuzz = fuzz_metadata(&root)?;
    let problems = drift(&shared, &fuzz)?;
    if !problems.is_empty() {
        bail!(
            "fuzz/Cargo.lock diverges from Cargo.lock; run `cargo xtask fuzz lock`:\n{}",
            problems.join("\n")
        );
    }
    println!(
        "fuzz/Cargo.lock is current and every package shared with Cargo.lock has the same version and source"
    );
    Ok(())
}

/// fuzz 侧每个包若在根锁里有同名、同 semver 兼容段的条目，版本与来源（含 registry 与 path patch 区分）必须完全一致；根锁没有同兼容段的包是 fuzz 独有依赖，放行。
pub(crate) fn drift(shared: &Value, fuzz: &Value) -> Result<Vec<String>> {
    let mut known: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (name, version, source) in packages(shared)? {
        known.entry(name).or_default().push((version, source));
    }
    let mut problems = Vec::new();
    for (name, version, source) in packages(fuzz)? {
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
pub(super) fn compat_class(version: &str) -> String {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let parts: Vec<&str> = core.split('.').collect();
    match parts.as_slice() {
        [major, ..] if *major != "0" => (*major).to_string(),
        ["0", minor, ..] if *minor != "0" => format!("0.{minor}"),
        _ => core.to_string(),
    }
}
