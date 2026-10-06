//! 根 `[workspace.dependencies]` 登记了的依赖，成员必须写 `workspace = true` 继承，内部 path 依赖同样如此；
//! 否则同一个包在各 manifest 里各写一份版本与 feature，升级时漏改一处就分叉。根上没有条目的依赖不作要求。

use crate::support;
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::path::PathBuf;
use toml::{Table, Value};

const SECTIONS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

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
    if !violations.is_empty() {
        for violation in &violations {
            eprintln!("FAIL {violation}");
        }
        bail!(
            "{} dependencies must inherit their [workspace.dependencies] entry",
            violations.len()
        );
    }
    println!(
        "PASS: {} member manifests inherit every dependency the root declares ({} shared entries)",
        members.len(),
        shared.len()
    );
    Ok(())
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
        let tables = std::iter::once((String::new(), &manifest)).chain(targets);
        for (prefix, table) in tables {
            for section in SECTIONS {
                let Some(entries) = table.get(section).and_then(Value::as_table) else {
                    continue;
                };
                for (name, entry) in entries {
                    let inherits = entry.get("workspace").and_then(Value::as_bool) == Some(true);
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

#[cfg(test)]
mod tests {
    use super::{shared_dependencies, violations};

    const ROOT: &str = "[workspace]\nmembers = [\"a\"]\n\n[workspace.dependencies]\nserde = \"1\"\nkxed-core = { path = \"crates/core\" }\n";

    fn member(text: &str) -> Vec<(String, String)> {
        vec![("a/Cargo.toml".to_owned(), text.to_owned())]
    }

    #[test]
    fn members_that_inherit_or_use_unlisted_dependencies_pass() {
        let shared = shared_dependencies(ROOT).unwrap();
        let text = "[package]\nname = \"a\"\n\n[dependencies]\nserde = { workspace = true, features = [\"derive\"] }\nkxed-core.workspace = true\ntokio = \"1\"\n";
        assert!(violations(&shared, &member(text)).unwrap().is_empty());
        let none = shared_dependencies("[workspace]\nmembers = []\n").unwrap();
        let local = "[dependencies]\nserde = \"1\"\nkxed-core = { path = \"../core\" }\n";
        assert!(violations(&none, &member(local)).unwrap().is_empty());
    }

    #[test]
    fn a_restated_version_or_internal_path_fails_in_every_dependency_table() {
        let shared = shared_dependencies(ROOT).unwrap();
        let text = "[dependencies]\nserde = \"1\"\n\n[dev-dependencies]\nkxed-core = { path = \"../crates/core\", features = [\"testing\"] }\n\n[target.'cfg(unix)'.build-dependencies]\nserde = { version = \"1\", workspace = false }\n";
        let found = violations(&shared, &member(text)).unwrap();
        assert_eq!(
            found,
            [
                "a/Cargo.toml: [dependencies] serde must use `workspace = true`",
                "a/Cargo.toml: [dev-dependencies] kxed-core must use `workspace = true`",
                "a/Cargo.toml: [target.cfg(unix).build-dependencies] serde must use `workspace = true`",
            ]
        );
    }
}
