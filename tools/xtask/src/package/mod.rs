mod consumers;
mod manifest;
mod sync;

use crate::manifest_check::version::LAYER_ZERO_DIRS;
use crate::support;
use anyhow::{bail, ensure, Context, Result};
use consumers::check_external_consumers;
use manifest::Package;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let metadata = support::cargo_metadata(&root)?;
    let packages = manifest::published(&metadata)?;
    check_package_metadata(&packages)?;
    let all_packages = all_publishable(&root, &packages)?;
    package_all(&root, &packages)?;
    check_external_consumers(&root, &metadata, &all_packages)?;
    println!(
        "PASS: packaged {} crates ({} layer-0 + {} workspace) and verified external consumers without third_party patches",
        all_packages.len(),
        LAYER_ZERO_DIRS.len(),
        packages.len()
    );
    Ok(())
}

/// 打包全部第 0..=10 层可发布 crate 并校验每个 `.crate` 归档不超过 `max_bytes`。
pub(crate) fn package_and_check_sizes(root: &Path, max_bytes: u64) -> Result<()> {
    let metadata = support::cargo_metadata(root)?;
    let packages = manifest::published(&metadata)?;
    check_package_metadata(&packages)?;
    let all_packages = all_publishable(root, &packages)?;
    package_all(root, &packages)?;
    let package_dir = support::metadata_target_directory(&metadata)?.join("package");
    for package in &all_packages {
        let archive = package_dir.join(format!("{}-{}.crate", package.name, package.version));
        let size = std::fs::metadata(&archive)
            .with_context(|| format!("missing packaged archive {}", archive.display()))?
            .len();
        ensure!(
            size <= max_bytes,
            "{} archive is {} bytes, exceeding crates.io limit of {max_bytes} bytes",
            archive.display(),
            size
        );
    }
    Ok(())
}

/// 确保 47 个 `.crate` 已打包并解包到 `target/package-consumers/crates/`，返回外部消费者测试所需的本地 `[patch.crates-io]`。
pub(crate) fn ensure_unpacked_patch_config(root: &Path) -> Result<String> {
    let metadata = support::cargo_metadata(root)?;
    let packages = manifest::published(&metadata)?;
    let all_packages = all_publishable(root, &packages)?;
    package_all(root, &packages)?;
    consumers::unpacked_patch_config(&metadata, &all_packages)
}

fn check_package_metadata(packages: &[Package]) -> Result<()> {
    for package in packages {
        let expected_docs = format!("https://docs.rs/{}", package.name);
        if package.documentation.as_deref() != Some(expected_docs.as_str()) {
            bail!(
                "{} must set documentation = {expected_docs:?}",
                package.name
            );
        }
        let Some(readme) = &package.readme else {
            bail!("{} must declare a README", package.name);
        };
        let readme_path = package.dir.join(readme);
        if !readme_path.is_file() {
            bail!(
                "{} README is missing: {}",
                package.name,
                readme_path.display()
            );
        }
    }
    Ok(())
}

fn all_publishable(root: &Path, workspace_packages: &[Package]) -> Result<Vec<Package>> {
    let version = workspace_packages
        .first()
        .context("workspace has no publishable packages")?
        .version
        .clone();
    let mut all = Vec::with_capacity(LAYER_ZERO_DIRS.len() + workspace_packages.len());
    for (name, rel_dir) in LAYER_ZERO_DIRS {
        let dir = root.join(rel_dir);
        let readme = dir
            .join("README.md")
            .is_file()
            .then(|| "README.md".to_owned());
        all.push(Package {
            name: (*name).to_owned(),
            version: version.clone(),
            dir,
            documentation: Some(format!("https://docs.rs/{name}")),
            readme,
        });
    }
    all.extend(workspace_packages.iter().cloned());
    Ok(all)
}

fn package_all(root: &Path, workspace_packages: &[Package]) -> Result<()> {
    let metadata = support::cargo_metadata(root)?;
    let target_dir = support::metadata_target_directory(&metadata)?;
    let layer_zero: BTreeMap<String, PathBuf> = LAYER_ZERO_DIRS
        .iter()
        .map(|(name, dir)| ((*name).to_owned(), root.join(dir)))
        .collect();

    for (name, dir) in LAYER_ZERO_DIRS {
        let mut command = Command::new("cargo");
        command
            .current_dir(dir)
            .env("CARGO_TARGET_DIR", &target_dir)
            .args(["package", "--allow-dirty", "--no-verify"]);
        if *name == "kxed-sea-orm-migration" {
            let sea_orm = root.join("third_party/sea-orm");
            command.args([
                "--config",
                &format!(
                    "patch.crates-io.kxed-sea-orm.path={:?}",
                    sea_orm.to_string_lossy()
                ),
            ]);
        }
        support::run(&mut command)?;
    }

    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .args(["package", "--locked", "--allow-dirty", "--no-verify"]);
    for (name, path) in &layer_zero {
        command.args([
            "--config",
            &format!("patch.crates-io.{name}.path={:?}", path.to_string_lossy()),
        ]);
    }
    for package in workspace_packages {
        command.args(["-p", &package.name]);
    }
    support::run(&mut command)
}
