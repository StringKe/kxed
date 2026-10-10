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
    upstream: &BTreeMap<String, PathBuf>,
) -> Result<()> {
    let target_directory = support::metadata_target_directory(metadata)?;
    let workspace = target_directory.join("package-consumers");
    let unpacked = unpack_all(&target_directory, packages, &workspace.join("crates"))?;
    let patch = consumer_patch_config(&unpacked, upstream);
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
    support::run(&mut consumer_cargo(arguments, consumer, target))
}

fn consumer_cargo(arguments: &[&str], consumer: &Path, target: &Path) -> Command {
    let mut command = support::standalone_cargo(consumer, target);
    command
        .args(arguments)
        .env("CARGO_PROFILE_DEV_DEBUG", "false")
        .env("CARGO_TERM_COLOR", "never");
    command
}

/// 打包的 crate 之外还要带上 `third_party/` 副本：改名的 kxed-fred、kxed-chitchat 不在 crates.io 上，
/// sqlx-core 未打补丁就测不到用户实际拿到的依赖组合。
fn consumer_patch_config(
    unpacked: &BTreeMap<String, PathBuf>,
    upstream: &BTreeMap<String, PathBuf>,
) -> String {
    let mut config = String::from("[patch.crates-io]\n");
    for (package, path) in unpacked.iter().chain(upstream) {
        config.push_str(&format!(
            "{package} = {{ path = {:?} }}\n",
            path.to_string_lossy()
        ));
    }
    config
}

/// 全 feature 解析里 manifest 位于 `third_party/` 下、没有 source 的包就是副本，按包名打 path 补丁。
pub(super) fn third_party_packages(
    metadata: &Value,
    third_party: &Path,
) -> Result<BTreeMap<String, PathBuf>> {
    let mut packages = BTreeMap::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let Some(manifest) = package["manifest_path"].as_str().map(Path::new) else {
            continue;
        };
        if !package["source"].is_null() || !manifest.starts_with(third_party) {
            continue;
        }
        let name = package["name"]
            .as_str()
            .context("cargo metadata package without a name")?;
        let directory = manifest
            .parent()
            .context("third_party manifest without a parent directory")?;
        packages.insert(name.to_owned(), directory.to_path_buf());
    }
    if packages.is_empty() {
        bail!("no third_party package resolved as a path package; consumers would build against unpatched crates.io releases");
    }
    Ok(packages)
}

#[cfg(test)]
mod tests {
    use super::{consumer_cargo, consumer_patch_config, third_party_packages};
    use crate::support::env_of;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    #[test]
    fn consumers_build_without_incremental_or_debuginfo_in_the_shared_consumer_target() {
        let command = consumer_cargo(
            &["run", "--locked"],
            Path::new("/c/app"),
            Path::new("/c/target"),
        );
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["run", "--locked"]);
        assert_eq!(command.get_current_dir(), Some(Path::new("/c/app")));
        for (name, value) in [
            ("CARGO_INCREMENTAL", "0"),
            ("CARGO_PROFILE_DEV_DEBUG", "false"),
            ("CARGO_TARGET_DIR", "/c/target"),
        ] {
            assert_eq!(env_of(&command, name), Some(value.as_ref()), "{name}");
        }
    }

    #[test]
    fn consumers_carry_every_third_party_copy_by_its_package_name() {
        let metadata = json!({"packages": [
            {"name": "kxed-fred", "source": null, "manifest_path": "/repo/third_party/fred/Cargo.toml"},
            {"name": "kxed-chitchat", "source": null, "manifest_path": "/repo/third_party/chitchat/Cargo.toml"},
            {"name": "sqlx-core", "source": null, "manifest_path": "/repo/third_party/sqlx-core/Cargo.toml"},
            {"name": "kxed-core", "source": null, "manifest_path": "/repo/crates/core/Cargo.toml"},
            {"name": "serde", "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "/registry/serde-1.0.228/Cargo.toml"},
        ]});
        let upstream = third_party_packages(&metadata, Path::new("/repo/third_party")).unwrap();
        assert_eq!(
            upstream.keys().collect::<Vec<_>>(),
            ["kxed-chitchat", "kxed-fred", "sqlx-core"]
        );
        let unpacked = BTreeMap::from([("kxed".to_string(), PathBuf::from("/pkg/kxed-0.1.0"))]);
        let config = consumer_patch_config(&unpacked, &upstream);
        for line in [
            "kxed = { path = \"/pkg/kxed-0.1.0\" }",
            "kxed-fred = { path = \"/repo/third_party/fred\" }",
            "sqlx-core = { path = \"/repo/third_party/sqlx-core\" }",
        ] {
            assert!(config.contains(line), "{config}");
        }
    }

    #[test]
    fn no_third_party_copy_fails_instead_of_building_unpatched() {
        let metadata = json!({"packages": [
            {"name": "kxed-core", "source": null, "manifest_path": "/repo/crates/core/Cargo.toml"},
        ]});
        assert!(third_party_packages(&metadata, Path::new("/repo/third_party")).is_err());
    }
}
