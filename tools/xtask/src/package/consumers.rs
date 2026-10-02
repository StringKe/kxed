use super::manifest::Package;
use super::sync::{sync_directory, write_if_changed};
use crate::support;
use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use tar::Archive;

/// consumer 工程顶层由 cargo 与本步骤生成的文件，同步 fixture 时既不复制也不删除。
const GENERATED: &[&str] = &["Cargo.toml", "Cargo.lock", ".cargo"];

pub(super) fn check_external_consumers(
    root: &Path,
    metadata: &Value,
    packages: &[Package],
) -> Result<()> {
    let target_directory = support::metadata_target_directory(metadata)?;
    let workspace = target_directory.join("package-consumers");
    let unpacked = unpack_all(&target_directory, packages, &workspace.join("crates"))?;
    let patch = consumer_patch_config(&unpacked);
    let target = workspace.join("target");
    let consumers = workspace.join("consumers");
    let fixtures = root.join("tests/repo/fixtures");
    let mut entries = std::fs::read_dir(&fixtures)
        .with_context(|| format!("could not read {}", fixtures.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    let mut names = BTreeSet::new();
    for entry in entries {
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let consumer = consumers.join(entry.file_name());
        prepare_consumer(&entry.path(), &consumer, &patch)?;
        names.insert(entry.file_name());
        consumer_command(&["generate-lockfile"], &consumer, &target)?;
        consumer_command(&["run", "--locked", "--quiet"], &consumer, &target)?;
    }
    for entry in std::fs::read_dir(&consumers)? {
        let entry = entry?;
        if !names.contains(&entry.file_name()) {
            std::fs::remove_dir_all(entry.path())
                .with_context(|| format!("could not remove {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// consumer 位于仓库 target 目录之下，空 `[workspace]` 让它自成 workspace 根，不被仓库根 workspace 收进去。
fn prepare_consumer(fixture: &Path, consumer: &Path, patch: &str) -> Result<()> {
    sync_directory(fixture, consumer, GENERATED)?;
    let manifest_path = fixture.join("Cargo.toml");
    let mut manifest = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("could not read {}", manifest_path.display()))?;
    manifest.push_str("\n[workspace]\n");
    write_if_changed(&consumer.join("Cargo.toml"), manifest.as_bytes())?;
    std::fs::create_dir_all(consumer.join(".cargo"))?;
    write_if_changed(&consumer.join(".cargo/config.toml"), patch.as_bytes())
}

/// 先解到临时目录再按内容同步到固定路径：路径不变、未改动的文件 mtime 不变，cargo 才能复用上次的产物。
fn unpack_all(
    target_directory: &Path,
    packages: &[Package],
    destination: &Path,
) -> Result<BTreeMap<String, PathBuf>> {
    let temporary = tempfile::Builder::new().prefix("kxed-package-").tempdir()?;
    let package_dir = target_directory.join("package");
    let mut unpacked = BTreeMap::new();
    for package in packages {
        let folder = format!("{}-{}", package.name, package.version);
        let archive_path = package_dir.join(format!("{folder}.crate"));
        if !archive_path.is_file() {
            bail!("missing package archive: {}", archive_path.display());
        }
        let archive = File::open(&archive_path)
            .with_context(|| format!("could not open {}", archive_path.display()))?;
        Archive::new(GzDecoder::new(archive))
            .unpack(temporary.path())
            .with_context(|| format!("could not unpack {}", archive_path.display()))?;
        if !temporary.path().join(&folder).join("README.md").is_file() {
            bail!("{} package archive omitted README.md", package.name);
        }
        unpacked.insert(package.name.clone(), destination.join(folder));
    }
    sync_directory(temporary.path(), destination, &[])?;
    Ok(unpacked)
}

fn consumer_command(arguments: &[&str], consumer: &Path, target: &Path) -> Result<()> {
    support::run(
        Command::new("cargo")
            .args(arguments)
            .current_dir(consumer)
            .env("CARGO_TARGET_DIR", target)
            .env("CARGO_PROFILE_DEV_DEBUG", "false")
            .env("CARGO_TERM_COLOR", "never"),
    )
}

fn consumer_patch_config(unpacked: &BTreeMap<String, PathBuf>) -> String {
    let mut config = String::from("[patch.crates-io]\n");
    for (package, path) in unpacked {
        config.push_str(&format!(
            "{package} = {{ path = {:?} }}\n",
            path.to_string_lossy()
        ));
    }
    config
}
