use super::manifest::PACKAGES;
use super::workspace_metadata;
use crate::support;
use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use tar::Archive;

pub(super) fn check_external_consumers(root: &Path) -> Result<()> {
    let temporary = tempfile::Builder::new().prefix("kxed-package-").tempdir()?;
    let unpacked = unpack_all(root, &temporary.path().join("crates"))?;
    let target = temporary.path().join("target");
    for fixture in [
        "package-consumer",
        "plugin-consumer",
        "official-plugin-consumer",
        "direct-plugin-consumer",
        "renamed-facade-consumer",
        "ws-plugin-consumer",
        "fly-consumer",
        "fly-seaorm-consumer",
        "task-redis-consumer",
    ] {
        let consumer = temporary.path().join(fixture);
        copy_directory(&root.join("tests/repo/fixtures").join(fixture), &consumer)?;
        std::fs::create_dir(consumer.join(".cargo"))?;
        std::fs::write(
            consumer.join(".cargo/config.toml"),
            consumer_patch_config(&unpacked),
        )?;
        for arguments in [&["generate-lockfile"][..], &["check", "--locked"][..]] {
            consumer_command(arguments, &consumer, &target)?;
        }
        consumer_command(&["run", "--locked", "--quiet"], &consumer, &target)?;
    }
    Ok(())
}

fn unpack_all(root: &Path, destination: &Path) -> Result<BTreeMap<String, PathBuf>> {
    std::fs::create_dir_all(destination)?;
    let metadata = workspace_metadata(root)?;
    let package_dir = target_directory(&metadata)?.join("package");
    let mut unpacked = BTreeMap::new();
    for package in PACKAGES {
        // 每个 crate 独立读取 cargo metadata 里的实际 version，而不是假设与 xtask 自身编译时
        // 的 workspace version 一致：一旦某个 crate 未来把 `version.workspace = true` 换成
        // 显式 version，archive 文件名会分叉，此处的错误要直接点出分叉而不是让人去猜文件去哪了。
        let published_version = package_version(&metadata, package.name)?;
        let folder = format!("{}-{}", package.name, published_version);
        let archive_path = package_dir.join(format!("{folder}.crate"));
        if !archive_path.is_file() {
            bail!(
                "missing package archive: {} (cargo metadata reports {} at version {}; \
                 confirm `cargo package -p {}` ran and its Cargo.toml version has not diverged \
                 from the workspace version used to build this archive name)",
                archive_path.display(),
                package.name,
                published_version,
                package.name,
            );
        }
        let archive = File::open(&archive_path)
            .with_context(|| format!("could not open {}", archive_path.display()))?;
        Archive::new(GzDecoder::new(archive))
            .unpack(destination)
            .with_context(|| format!("could not unpack {}", archive_path.display()))?;
        let folder = destination.join(folder);
        if !folder.join("README.md").is_file() {
            bail!("{} package archive omitted README.md", package.name);
        }
        unpacked.insert(package.name.to_owned(), folder);
    }
    Ok(unpacked)
}

fn package_version<'a>(metadata: &'a Value, name: &str) -> Result<&'a str> {
    metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
        .iter()
        .find(|package| package["name"].as_str() == Some(name))
        .with_context(|| format!("cargo metadata omitted {name}"))?["version"]
        .as_str()
        .with_context(|| format!("{name} is missing a version in cargo metadata"))
}

fn target_directory(metadata: &Value) -> Result<PathBuf> {
    let directory = metadata["target_directory"]
        .as_str()
        .context("cargo metadata omitted target_directory")?;
    Ok(PathBuf::from(directory))
}

fn consumer_command(arguments: &[&str], consumer: &Path, target: &Path) -> Result<()> {
    support::run(
        Command::new("cargo")
            .args(arguments)
            .current_dir(consumer)
            .env("CARGO_TARGET_DIR", target)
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

fn copy_directory(source: &Path, destination: &Path) -> Result<()> {
    std::fs::create_dir(destination)
        .with_context(|| format!("could not create {}", destination.display()))?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = destination.join(entry.file_name());
        if kind.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        } else {
            bail!("package fixture may only contain files and directories");
        }
    }
    Ok(())
}
