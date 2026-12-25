//! 探测 `kxed` 在给定 feature 组合下的依赖树是否包含被根 `[patch.crates-io]` 替换的包或指定 crate。

use crate::support;
use anyhow::{Context, Result};
use std::collections::BTreeSet;
use std::process::Command;
use toml::{Table, Value};

/// kxed 开了这组 feature 后，依赖树是否含根 `[patch.crates-io]` 列出的包。
pub(crate) fn pulls_patched_crate(features: &[String]) -> Result<bool> {
    let root = support::workspace_root();
    let manifest =
        std::fs::read_to_string(root.join("Cargo.toml")).context("reading Cargo.toml")?;
    Ok(tree_uses(
        &kxed_tree(features)?,
        &patched_crates(&manifest)?,
    ))
}

/// kxed 开了这组 feature 后，依赖树是否含指定名字的包。
pub(crate) fn pulls_crate(features: &[String], names: &[&str]) -> Result<bool> {
    let names = names.iter().map(|name| (*name).to_owned()).collect();
    Ok(tree_uses(&kxed_tree(features)?, &names))
}

/// `package` 在 `--all-features` 下的 normal 依赖树（含间接依赖）中命中的禁止包名。
pub(crate) fn forbidden_crates_all_features(
    package: &str,
    forbidden: &[&str],
) -> Result<Vec<String>> {
    let mut command = Command::new("cargo");
    command.current_dir(support::workspace_root()).args([
        "tree",
        "--locked",
        "-p",
        package,
        "--all-features",
        "-e",
        "normal",
        "--prefix",
        "none",
    ]);
    let output = support::output(&mut command)?;
    let tree = String::from_utf8_lossy(&output.stdout);
    let wanted: BTreeSet<&str> = forbidden.iter().copied().collect();
    let found: BTreeSet<String> = tree
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| wanted.contains(name))
        .map(str::to_owned)
        .collect();
    Ok(found.into_iter().collect())
}

fn kxed_tree(features: &[String]) -> Result<String> {
    let mut command = Command::new("cargo");
    command.current_dir(support::workspace_root()).args([
        "tree", "--locked", "-p", "kxed", "-e", "normal", "--prefix", "none",
    ]);
    if !features.is_empty() {
        command.arg("--features").arg(features.join(","));
    }
    let output = support::output(&mut command)?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(crate) fn patched_crates(manifest: &str) -> Result<BTreeSet<String>> {
    let table: Table = manifest
        .parse()
        .context("root Cargo.toml is not valid TOML")?;
    Ok(table
        .get("patch")
        .and_then(|patch| patch.get("crates-io"))
        .and_then(Value::as_table)
        .map(|patches| patches.keys().cloned().collect())
        .unwrap_or_default())
}

/// `cargo tree --prefix none` 每行以包名开头。
pub(crate) fn tree_uses(tree: &str, patched: &BTreeSet<String>) -> bool {
    tree.lines()
        .filter_map(|line| line.split_whitespace().next())
        .any(|name| patched.contains(name))
}

/// 应用 `[dependencies]` 与 `[dev-dependencies]` 里 `kxed` 依赖写的 feature，两处合并后测试与运行用同一组。
pub(crate) fn kxed_features(manifest: &Table) -> Vec<String> {
    let mut features = BTreeSet::new();
    for section in ["dependencies", "dev-dependencies"] {
        let listed = manifest
            .get(section)
            .and_then(|table| table.get("kxed"))
            .and_then(|kxed| kxed.get("features"))
            .and_then(Value::as_array);
        features.extend(
            listed
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
    }
    features.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::{kxed_features, patched_crates, pulls_crate, pulls_patched_crate, tree_uses};

    #[test]
    fn the_tree_decides_by_package_name() {
        let patched = patched_crates(
            "[patch.crates-io]\nsea-orm = { path = \"x\" }\nobject_store = { path = \"y\" }\n",
        )
        .unwrap();
        let tree = "kxed v0.0.1-alpha (/repo)\nserde v1.0.0\nsea-orm-macros v2.0.0 (proc-macro)\n";
        assert!(!tree_uses(tree, &patched));
        assert!(tree_uses(
            &format!("{tree}sea-orm v2.0.4 (/repo/third_party/sea-orm)\n"),
            &patched
        ));
        assert!(patched_crates("[workspace]\n").unwrap().is_empty());
    }

    #[test]
    fn features_from_both_dependency_sections_are_merged() {
        let manifest = "[dependencies]\nkxed = { git = \"g\", features = [\"auth\", \"security\"] }\n[dev-dependencies]\nkxed = { git = \"g\", features = [\"testing\", \"auth\"] }\n";
        assert_eq!(
            kxed_features(&manifest.parse().unwrap()),
            ["auth", "security", "testing"]
        );
        assert!(
            kxed_features(&"[dependencies]\nkxed = { git = \"g\" }\n".parse().unwrap()).is_empty()
        );
    }

    #[test]
    fn only_database_and_object_store_features_pull_a_patched_crate() {
        assert!(!pulls_patched_crate(&[]).unwrap());
        assert!(!pulls_patched_crate(&["security".to_owned(), "rpc-ts".to_owned()]).unwrap());
        assert!(pulls_patched_crate(&["task-sqlite".to_owned()]).unwrap());
        assert!(pulls_patched_crate(&["object-store".to_owned()]).unwrap());
    }

    #[test]
    fn the_sqlite_copies_enter_only_through_database_features() {
        let copies = ["kxed-sea-orm", "kxed-sea-orm-migration"];
        assert!(!pulls_crate(&[], &copies).unwrap());
        assert!(pulls_crate(&["seaorm-sqlite".to_owned()], &copies).unwrap());
    }
}
