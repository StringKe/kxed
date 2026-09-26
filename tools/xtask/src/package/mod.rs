mod consumers;
mod manifest;

use crate::support;
use anyhow::{bail, Context, Result};
use consumers::check_external_consumers;
use manifest::{by_name, PACKAGES};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    check_package_metadata(&root)?;
    package_all(&root)?;
    check_external_consumers(&root)?;
    println!(
        "PASS: packaged {} crates and ran facade and direct consumers",
        PACKAGES.len()
    );
    Ok(())
}

fn check_package_metadata(root: &Path) -> Result<()> {
    let metadata = workspace_metadata(root)?;
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?;
    for expected in PACKAGES {
        let package = packages
            .iter()
            .find(|package| package["name"].as_str() == Some(expected.name))
            .with_context(|| format!("cargo metadata omitted {}", expected.name))?;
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

fn package_all(root: &Path) -> Result<()> {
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
        for dependency in package.dependencies {
            let dependency = by_name(dependency)?;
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

fn workspace_metadata(root: &Path) -> Result<Value> {
    let output = support::output(Command::new("cargo").current_dir(root).args([
        "metadata",
        "--locked",
        "--no-deps",
        "--format-version",
        "1",
    ]))?;
    serde_json::from_slice(&output.stdout).context("invalid cargo metadata")
}
