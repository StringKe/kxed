mod consumers;
mod manifest;
mod sync;

use crate::support;
use anyhow::{bail, Result};
use consumers::check_external_consumers;
use manifest::Package;
use std::path::Path;
use std::process::Command;

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let metadata = support::cargo_metadata(&root)?;
    let packages = manifest::published(&metadata)?;
    check_package_metadata(&packages)?;
    package_all(&root, &packages)?;
    check_external_consumers(&root, &metadata, &packages)?;
    println!(
        "PASS: packaged {} crates and ran facade and direct consumers",
        packages.len()
    );
    Ok(())
}

fn check_package_metadata(packages: &[Package]) -> Result<()> {
    for package in packages {
        let documentation = format!("https://docs.rs/{}", package.name);
        if package.documentation.as_deref() != Some(documentation.as_str()) {
            bail!("{} must declare its docs.rs URL", package.name);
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
fn package_all(root: &Path, packages: &[Package]) -> Result<()> {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .args(["package", "--locked", "--allow-dirty", "--no-verify"]);
    for package in packages {
        command.args(["-p", &package.name]);
    }
    support::run(&mut command)
}
