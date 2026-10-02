use super::manifest::Package;
use crate::support;
use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use tar::Archive;

pub(super) fn check_external_consumers(
    root: &Path,
    metadata: &Value,
    packages: &[Package],
) -> Result<()> {
    let temporary = tempfile::Builder::new().prefix("kxed-package-").tempdir()?;
    let unpacked = unpack_all(metadata, packages, &temporary.path().join("crates"))?;
    let target = temporary.path().join("target");
    let fixtures = root.join("tests/repo/fixtures");
    let mut entries = std::fs::read_dir(&fixtures)
        .with_context(|| format!("could not read {}", fixtures.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let consumer = temporary.path().join(entry.file_name());
        copy_directory(&entry.path(), &consumer)?;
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

fn unpack_all(
    metadata: &Value,
    packages: &[Package],
    destination: &Path,
) -> Result<BTreeMap<String, PathBuf>> {
    std::fs::create_dir_all(destination)?;
    let package_dir = support::metadata_target_directory(metadata)?.join("package");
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
            .unpack(destination)
            .with_context(|| format!("could not unpack {}", archive_path.display()))?;
        let folder = destination.join(folder);
        if !folder.join("README.md").is_file() {
            bail!("{} package archive omitted README.md", package.name);
        }
        unpacked.insert(package.name.clone(), folder);
    }
    Ok(unpacked)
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
