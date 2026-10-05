//! `third_party/` 的补丁副本以 path 包进入依赖图，lockfile 里没有 registry source，cargo audit 会跳过它们。
//! 这里按补丁的上游名与版本合成一份只含 crates.io source 的 lockfile 单独审计，不带任何 ignore。

use super::FUZZ_MANIFEST;
use crate::support;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

pub(super) fn audit(root: &Path) -> Result<()> {
    let third_party = root.join("third_party");
    let workspace = support::metadata(root, None)?;
    let mut packages = patched_packages(&workspace, &third_party);
    packages.extend(patched_packages(
        &support::metadata(root, Some(FUZZ_MANIFEST))?,
        &third_party,
    ));
    if packages.is_empty() {
        bail!("no third_party patch resolved as a path package; the patched-package audit would check nothing");
    }
    let directory = support::metadata_target_directory(&workspace)?.join("advisory");
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    let lock = directory.join("third-party.lock");
    std::fs::write(&lock, render_lock(&packages))
        .with_context(|| format!("could not write {}", lock.display()))?;
    support::run(
        Command::new("cargo")
            .current_dir(root)
            .args(["audit", "--file"])
            .arg(&lock),
    )
}

/// workspace 成员同样没有 source，只有 manifest 位于 `third_party/` 下的才是补丁副本。
pub(super) fn patched_packages(metadata: &Value, third_party: &Path) -> BTreeSet<(String, String)> {
    metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|package| package["source"].is_null())
        .filter(|package| {
            package["manifest_path"]
                .as_str()
                .is_some_and(|path| Path::new(path).starts_with(third_party))
        })
        .filter_map(|package| {
            Some((
                package["name"].as_str()?.to_owned(),
                package["version"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

pub(super) fn render_lock(packages: &BTreeSet<(String, String)>) -> String {
    let mut lock = String::from("version = 4\n");
    for (name, version) in packages {
        lock.push_str(&format!(
            "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"{CRATES_IO}\"\n"
        ));
    }
    lock
}
