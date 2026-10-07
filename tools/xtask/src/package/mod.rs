mod consumers;
mod manifest;
mod sync;

use crate::support;
use anyhow::{bail, Result};
use consumers::{check_external_consumers, third_party_packages};
use manifest::Package;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let metadata = support::cargo_metadata(&root)?;
    let packages = manifest::published(&metadata)?;
    check_package_metadata(&packages)?;
    let upstream =
        third_party_packages(&support::metadata(&root, None)?, &root.join("third_party"))?;
    package_all(&root, &packages, &upstream)?;
    check_external_consumers(&root, &metadata, &packages, &upstream)?;
    println!(
        "PASS: packaged {} crates and ran facade and direct consumers",
        packages.len()
    );
    Ok(())
}

/// 不发布到 crates.io，没有 docs.rs 页面；文档入口是仓库的 docs 索引。
const DOCUMENTATION: &str = "https://github.com/StringKE/kxed/blob/main/docs/README.md";

fn check_package_metadata(packages: &[Package]) -> Result<()> {
    for package in packages {
        if package.documentation.as_deref() != Some(DOCUMENTATION) {
            bail!(
                "{} must set documentation = {DOCUMENTATION:?}",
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

/// 一次打包全部发布包，cargo 按「同仓依赖随之发布」解析彼此的依赖，dev 依赖也包括在内。
/// 打包时 path 依赖改按 crates.io 解析，crates.io 上没有的 kxed-fred、kxed-chitchat 要经 patch 指回副本。
fn package_all(
    root: &Path,
    packages: &[Package],
    upstream: &BTreeMap<String, PathBuf>,
) -> Result<()> {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .args(["package", "--locked", "--allow-dirty", "--no-verify"]);
    for (name, path) in upstream {
        command.args([
            "--config",
            &format!("patch.crates-io.{name}.path={:?}", path.to_string_lossy()),
        ]);
    }
    for package in packages {
        command.args(["-p", &package.name]);
    }
    support::run(&mut command)
}
