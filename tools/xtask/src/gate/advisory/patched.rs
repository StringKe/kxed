//! `third_party/` 的补丁副本以 path 包进入依赖图，lockfile 里没有 registry source，cargo audit 会跳过它们；这里按补丁的上游名与版本合成一份只含 crates.io source 的 lockfile 单独审计，不带任何 ignore。

use super::FUZZ_MANIFEST;
use crate::support;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

pub(super) fn audit(root: &Path) -> Result<()> {
    let third_party = root.join("third_party");
    let workspace = support::metadata(root, None)?;
    let mut packages = patched_packages(&workspace, &third_party)?;
    packages.extend(patched_packages(
        &support::metadata(root, Some(FUZZ_MANIFEST))?,
        &third_party,
    )?);
    if packages.is_empty() {
        bail!(
            "no third_party patch resolved as a path package; the patched-package audit would check nothing"
        );
    }
    let directory = support::metadata_target_directory(&workspace)?.join("advisory");
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    let lock = directory.join("third-party.lock");
    std::fs::write(&lock, render_lock(&packages))
        .with_context(|| format!("could not write {}", lock.display()))?;
    support::run(&mut super::audit_command(root, &lock))
}

/// workspace 成员同样没有 source，只有 manifest 位于 `third_party/` 下的才是补丁副本；副本可能改名（kxed-fred），审计必须用 `package.metadata.kxed.upstream` 的上游名，缺字段不回退到包名。
pub(super) fn patched_packages(
    metadata: &Value,
    third_party: &Path,
) -> Result<BTreeSet<(String, String)>> {
    let mut packages = BTreeSet::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let under_third_party = package["manifest_path"]
            .as_str()
            .is_some_and(|path| Path::new(path).starts_with(third_party));
        if !package["source"].is_null() || !under_third_party {
            continue;
        }
        let name = package["name"].as_str().unwrap_or("<unnamed>");
        let Some(upstream) = package["metadata"]["kxed"]["upstream"].as_str() else {
            bail!(
                "third_party package {name} has no package.metadata.kxed.upstream; the advisory audit cannot name its crates.io release"
            );
        };
        let Some(version) = package["metadata"]["kxed"]["upstream-version"]
            .as_str()
            .or_else(|| package["version"].as_str())
        else {
            bail!("third_party package {name} has no version in cargo metadata");
        };
        packages.insert((upstream.to_owned(), version.to_owned()));
    }
    Ok(packages)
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
