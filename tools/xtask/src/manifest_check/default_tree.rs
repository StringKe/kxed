//! `kxed` 不开任何 feature 时依赖树里没有被 `[patch.crates-io]` 替换的包，也没有可选插件、Livecell UI、数据库与 Redis 依赖：
//! 这些依赖只经显式 feature 进入；同时服务端全特性依赖树禁止引入 `axum`/`axum-core`（含间接依赖），且 workspace 任何成员禁止直接依赖 `tower-http`。

use crate::readme_consumer::{forbidden_crates_all_features, pulls_crate, pulls_patched_crate};
use anyhow::{Context, Result};
use toml::{Table, Value};

/// 改名成 `kxed-*` 的可选层与驱动副本不在补丁表里，仍要挡在缺省依赖树之外。
const FORBIDDEN_DEFAULT_CRATES: [&str; 6] = [
    "kxed-plugins",
    "kxed-livecell",
    "kxed-sea-orm",
    "kxed-sea-orm-migration",
    "kxed-fred",
    "kxed-llrt",
];

/// 服务端在任何 feature 组合下都禁止引入（含间接依赖）的旧 HTTP 生态包。
const FORBIDDEN_SERVER_HTTP_CRATES: [&str; 2] = ["axum", "axum-core"];

/// workspace 任何成员都禁止直接声明依赖的旧 HTTP 中间件包（允许仅作为 `reqwest` 内部传递依赖存在）。
const FORBIDDEN_DIRECT_HTTP_CRATES: [&str; 3] = ["axum", "axum-core", "tower-http"];

const DEP_SECTIONS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

pub(crate) fn violations(members: &[(String, String)]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    if pulls_patched_crate(&[])? || pulls_crate(&[], &FORBIDDEN_DEFAULT_CRATES)? {
        found.push(
            "crates/kxed/Cargo.toml: the kxed default feature set pulls an optional plugin, Livecell UI, database, or Redis crate; keep them behind opt-in features so a minimal app loads only core and runtime".to_owned(),
        );
    }
    let legacy_http = forbidden_crates_all_features("kxed", &FORBIDDEN_SERVER_HTTP_CRATES)?;
    if !legacy_http.is_empty() {
        found.push(format!(
            "crates/kxed/Cargo.toml: `kxed --all-features` pulls forbidden legacy HTTP crate(s) [{}]; keep axum and axum-core out of the server dependency tree (including transitive deps)",
            legacy_http.join(", ")
        ));
    }
    found.extend(direct_dep_violations(members)?);
    Ok(found)
}

pub(crate) fn direct_dep_violations(members: &[(String, String)]) -> Result<Vec<String>> {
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
            for section in DEP_SECTIONS {
                let Some(entries) = table.get(section).and_then(Value::as_table) else {
                    continue;
                };
                for (name, entry) in entries {
                    let pkg = entry
                        .get("package")
                        .and_then(Value::as_str)
                        .unwrap_or(name.as_str());
                    if FORBIDDEN_DIRECT_HTTP_CRATES.contains(&pkg) {
                        found.push(format!(
                            "{label}: [{prefix}{section}] directly depends on forbidden legacy HTTP crate `{pkg}`; keep axum, axum-core and tower-http out of direct workspace dependencies"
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
    use super::{direct_dep_violations, violations};
    use crate::support;
    use std::path::PathBuf;

    #[test]
    fn the_repository_default_tree_needs_no_patch() {
        let root = support::workspace_root();
        let metadata = support::cargo_metadata(&root).unwrap();
        let members: Vec<(String, String)> = metadata["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|package| {
                let path = PathBuf::from(package["manifest_path"].as_str().unwrap());
                let text = std::fs::read_to_string(&path).unwrap();
                let label = path
                    .strip_prefix(&root)
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                (label, text)
            })
            .collect();
        assert_eq!(violations(&members).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn direct_tower_http_dependency_is_rejected() {
        let members = vec![(
            "crates/example/Cargo.toml".to_owned(),
            r#"
[package]
name = "example"
version = "0.1.0"

[dependencies]
tower-http = "0.6"

[dev-dependencies]
renamed = { package = "tower-http", version = "0.6" }

[target.'cfg(unix)'.dependencies]
axum = "0.8"
"#
            .to_owned(),
        )];
        let found = direct_dep_violations(&members).unwrap();
        assert_eq!(found.len(), 3, "{found:?}");
    }
}
