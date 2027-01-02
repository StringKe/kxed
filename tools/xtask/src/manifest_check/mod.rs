//! 根 `[workspace.dependencies]` 登记了的依赖，成员必须写 `workspace = true` 继承，内部 path 依赖同样如此；
//! 否则同一个包在各 manifest 里各写一份版本与 feature，升级时漏改一处就分叉。根上没有条目的依赖不作要求。
//! 同一份 `cargo metadata` 还核对 crate 之间的依赖方向，见 `direction`。

mod about_features;
mod config_sections;
mod default_tree;
mod direction;
mod driver_storage;
mod facade_exports;
mod host_feature;
mod metadata;
mod naming;
#[cfg(test)]
mod naming_tests;
mod plugin_migrations;
#[cfg(test)]
mod tests;
pub(crate) mod version;
#[cfg(test)]
mod version_tests;

use crate::support;
use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use toml::{Table, Value};

const SECTIONS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

pub(super) fn walk_prod_rs(dir: &Path, visit: &mut impl FnMut(&Path, String)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                walk_prod_rs(&path, visit);
            }
            continue;
        }
        if name.ends_with(".rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            visit(&path, text);
        }
    }
}

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let manifest =
        std::fs::read_to_string(root.join("Cargo.toml")).context("reading Cargo.toml")?;
    let shared = shared_dependencies(&manifest)?;
    let metadata = support::cargo_metadata(&root)?;
    let mut members = Vec::new();
    for package in metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
    {
        let path = PathBuf::from(
            package["manifest_path"]
                .as_str()
                .context("cargo metadata omitted manifest_path")?,
        );
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let label = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .display()
            .to_string();
        members.push((label, text));
    }
    let violations = violations(&shared, &members)?;
    let lints = workspace_lints_violations(&members)?;
    let directions = direction::violations(&direction::packages(&metadata, &root)?);
    let facade = std::fs::read_to_string(root.join("crates/kxed/Cargo.toml"))
        .context("reading crates/kxed/Cargo.toml")?;
    let about_rs =
        std::fs::read_to_string(root.join("crates/kxed/src/app/cli/builtin/about/mod.rs"))
            .context("reading crates/kxed/src/app/cli/builtin/about/mod.rs")?;
    let about_feats = about_features::violations(&facade, &about_rs)?;
    let facade_exp = facade_exports::workspace_violations(&root);
    let migrations = plugin_migrations::workspace_violations(&root);
    let sections = config_sections::workspace_violations(&root);
    let storages = driver_storage::violations(&facade)?;
    let names = naming::violations(&tracked_manifests(&root)?)?;
    let hosts = host_feature::violations(&tracked_manifests(&root)?)?;
    let trees = default_tree::violations(&members)?;
    let versions = version::violations(&root, &manifest, &metadata)?;
    for violation in violations
        .iter()
        .chain(&lints)
        .chain(&directions)
        .chain(&about_feats)
        .chain(&facade_exp)
        .chain(&migrations)
        .chain(&sections)
        .chain(&storages)
        .chain(&names)
        .chain(&hosts)
        .chain(&trees)
        .chain(&versions)
    {
        eprintln!("FAIL {violation}");
    }
    if !violations.is_empty()
        || !lints.is_empty()
        || !directions.is_empty()
        || !about_feats.is_empty()
        || !facade_exp.is_empty()
        || !migrations.is_empty()
        || !sections.is_empty()
        || !storages.is_empty()
        || !names.is_empty()
        || !hosts.is_empty()
        || !trees.is_empty()
        || !versions.is_empty()
    {
        bail!(
            "{} dependencies must inherit their [workspace.dependencies] entry; {} members must set [lints] workspace = true; {} dependencies break the crate dependency direction in docs/maintainers/LAYOUT.md; {} about.rs features drift from crates/kxed/Cargo.toml; {} facade re-exports missing; {} plugin migrations unregistered; {} config_section wiring checks failed; {} facade driver features miss an auth or session storage; {} package, binary or feature names break docs/maintainers/NAMING.md; {} manifests enable kxed-runtime/procedure-host without being a host adapter; {} default dependency trees hold a patched or optional crate; {} version or crates.io metadata checks failed",
            violations.len(),
            lints.len(),
            directions.len(),
            about_feats.len(),
            facade_exp.len(),
            migrations.len(),
            sections.len(),
            storages.len(),
            names.len(),
            hosts.len(),
            trees.len(),
            versions.len()
        );
    }
    println!(
        "PASS: {} member manifests inherit every dependency the root declares ({} shared entries), follow the crate dependency direction and name packages, binaries and features as docs/maintainers/NAMING.md derives them",
        members.len(),
        shared.len()
    );
    Ok(())
}

/// git 跟踪的全部 `Cargo.toml`（含不在 workspace 里的 fixture 工程），`third_party/` 的上游副本除外。
fn tracked_manifests(root: &Path) -> Result<Vec<(String, String)>> {
    let output = support::output(
        Command::new("git")
            .args(["ls-files", "-z"])
            .current_dir(root),
    )?;
    let mut manifests = Vec::new();
    for name in output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let name = std::str::from_utf8(name).context("git returned a non-UTF-8 path")?;
        let manifest = name == "Cargo.toml" || name.ends_with("/Cargo.toml");
        if manifest && !name.starts_with("third_party/") {
            let text = std::fs::read_to_string(root.join(name))
                .with_context(|| format!("reading {name}"))?;
            manifests.push((name.to_owned(), text));
        }
    }
    Ok(manifests)
}

pub(crate) fn shared_dependencies(root: &str) -> Result<BTreeSet<String>> {
    let table: Table = root.parse().context("root Cargo.toml is not valid TOML")?;
    Ok(table
        .get("workspace")
        .and_then(|workspace| workspace.get("dependencies"))
        .and_then(Value::as_table)
        .map(|entries| entries.keys().cloned().collect())
        .unwrap_or_default())
}

pub(crate) fn violations(
    shared: &BTreeSet<String>,
    members: &[(String, String)],
) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for (label, text) in members {
        let manifest: Table = text
            .parse()
            .with_context(|| format!("{label} is not valid TOML"))?;
        let targets = manifest
            .get("target")
            .and_then(Value::as_table)
            .into_iter()
            .flat_map(|targets| {
                targets
                    .iter()
                    .filter_map(|(cfg, value)| Some((format!("target.{cfg}."), value.as_table()?)))
            });
        let own = manifest
            .get("package")
            .and_then(|package| package.get("name"))
            .and_then(Value::as_str);
        let tables = std::iter::once((String::new(), &manifest)).chain(targets);
        for (prefix, table) in tables {
            for section in SECTIONS {
                let Some(entries) = table.get(section).and_then(Value::as_table) else {
                    continue;
                };
                for (name, entry) in entries {
                    let inherits = entry.get("workspace").and_then(Value::as_bool) == Some(true);
                    if section == "dev-dependencies" && own == Some(name.as_str()) {
                        if inherits || entry.get("version").is_some() {
                            found.push(format!(
                                "{label}: [{prefix}{section}] {name} is the crate itself; write only `path = \".\"` so `cargo package` strips it"
                            ));
                        }
                        continue;
                    }
                    if shared.contains(name) && !inherits {
                        found.push(format!(
                            "{label}: [{prefix}{section}] {name} must use `workspace = true`"
                        ));
                    }
                }
            }
        }
    }
    Ok(found)
}

/// 每个 workspace 成员包必须写 `[lints] workspace = true`，否则根 `[workspace.lints]`（如 `clippy::large_futures`）对其不生效。
pub(crate) fn workspace_lints_violations(members: &[(String, String)]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for (label, text) in members {
        let manifest: Table = text
            .parse()
            .with_context(|| format!("{label} is not valid TOML"))?;
        let inherits = manifest
            .get("lints")
            .and_then(|lints| lints.get("workspace"))
            .and_then(Value::as_bool)
            == Some(true);
        if !inherits {
            found.push(format!("{label}: must declare `[lints] workspace = true`"));
        }
    }
    Ok(found)
}
