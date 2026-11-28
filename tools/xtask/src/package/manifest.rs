use anyhow::{Context, Result};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone)]
pub(super) struct Package {
    pub(super) name: String,
    pub(super) version: String,
    pub(super) dir: PathBuf,
    pub(super) documentation: Option<String>,
    pub(super) readme: Option<String>,
}

/// workspace 成员里没有 `publish = false` 的包就是要发布到 crates.io 的包。
pub(super) fn published(metadata: &Value) -> Result<Vec<Package>> {
    let members = metadata["workspace_members"]
        .as_array()
        .context("cargo metadata omitted workspace_members")?;
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?;
    let mut published = Vec::new();
    for package in packages {
        if !members.contains(&package["id"]) || !package["publish"].is_null() {
            continue;
        }
        let name = text(package, "name")?;
        let manifest = PathBuf::from(text(package, "manifest_path")?);
        published.push(Package {
            version: text(package, "version")?,
            dir: manifest
                .parent()
                .with_context(|| format!("{name} manifest has no parent"))?
                .to_path_buf(),
            documentation: package["documentation"].as_str().map(str::to_owned),
            readme: package["readme"].as_str().map(str::to_owned),
            name,
        });
    }
    Ok(published)
}

fn text(package: &Value, field: &str) -> Result<String> {
    package[field]
        .as_str()
        .map(str::to_owned)
        .with_context(|| format!("cargo metadata package omitted {field}"))
}
