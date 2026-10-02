mod consumers;
mod manifest;

use crate::support;
use anyhow::{bail, Context, Result};
use consumers::check_external_consumers;
use manifest::{Package, PACKAGES};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let metadata = support::cargo_metadata(&root)?;
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?;
    check_package_metadata(&root, packages)?;
    package_all(&root, packages)?;
    check_external_consumers(&root)?;
    println!(
        "PASS: packaged {} crates and ran facade and direct consumers",
        PACKAGES.len()
    );
    Ok(())
}

fn find<'a>(packages: &'a [Value], name: &str) -> Result<&'a Value> {
    packages
        .iter()
        .find(|package| package["name"].as_str() == Some(name))
        .with_context(|| format!("cargo metadata omitted {name}"))
}

fn check_package_metadata(root: &Path, packages: &[Value]) -> Result<()> {
    for expected in PACKAGES {
        let package = find(packages, expected.name)?;
        let documentation = format!("https://docs.rs/{}", expected.name);
        if package["documentation"].as_str() != Some(documentation.as_str()) {
            bail!("{} must declare its docs.rs URL", expected.name);
        }
        let readme = package["readme"]
            .as_str()
            .with_context(|| format!("{} must declare a README", expected.name))?;
        let readme_path = root.join(expected.path).join(readme);
        if !readme_path.is_file() {
            bail!(
                "{} README is missing: {}",
                expected.name,
                readme_path.display()
            );
        }
    }
    Ok(())
}

/// cargo package 连 dev 依赖也按 crates.io 解析，同仓包都要 patch 回本地路径。
fn published_dependencies(packages: &[Value], name: &str) -> Result<Vec<&'static Package>> {
    let dependencies = find(packages, name)?["dependencies"]
        .as_array()
        .with_context(|| format!("cargo metadata omitted {name} dependencies"))?;
    Ok(PACKAGES
        .iter()
        .filter(|package| {
            dependencies
                .iter()
                .any(|dependency| dependency["name"].as_str() == Some(package.name))
        })
        .collect())
}

fn package_all(root: &Path, packages: &[Value]) -> Result<()> {
    for package in PACKAGES {
        let mut command = Command::new("cargo");
        command.current_dir(root).args([
            "package",
            "--locked",
            "--allow-dirty",
            "--no-verify",
            "-p",
            package.name,
        ]);
        for dependency in published_dependencies(packages, package.name)? {
            command.args([
                "--config",
                &format!(
                    "patch.crates-io.{}.path=\"{}\"",
                    dependency.name, dependency.path
                ),
            ]);
        }
        support::run(&mut command)?;
    }
    Ok(())
}
