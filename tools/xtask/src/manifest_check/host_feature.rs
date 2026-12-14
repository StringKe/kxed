//! `kxed-runtime` 的 `procedure-host` feature 只给宿主 adapter 用：它让调用方构造对外与凭据 `Caller`，
//! 绕过流水线就只剩权限位。facade 不导出这个 feature，应用拿不到它。

use anyhow::{Context, Result};
use toml::{Table, Value};

const RUNTIME: &str = "kxed-runtime";
const HOST: &str = "procedure-host";
/// 能启用 `kxed-runtime/procedure-host` 的 package。
const HOST_OWNERS: &[&str] = &[
    "kxed",
    "kxed-runtime",
    "kxed-plugins",
    "kxed-client-core",
    "kxed-tauri",
    "kxed-webview",
];
const FACADE: &str = "crates/kxed/Cargo.toml";
const SECTIONS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// `manifests` 是（相对仓库根的 `Cargo.toml` 路径, 内容）。
pub(crate) fn violations(manifests: &[(String, String)]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for (path, text) in manifests {
        let manifest: Table = text
            .parse()
            .with_context(|| format!("{path} is not valid TOML"))?;
        let owner = manifest
            .get("package")
            .and_then(|package| package.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        found.extend(host_uses(path, owner, &manifest));
        if path == FACADE {
            found.extend(facade_forwards(&manifest));
        }
    }
    Ok(found)
}

fn host_uses(path: &str, owner: &str, manifest: &Table) -> Vec<String> {
    let mut found = Vec::new();
    for (prefix, table) in tables(manifest) {
        for section in SECTIONS {
            let Some(entries) = table.get(section).and_then(Value::as_table) else {
                continue;
            };
            let Some(dependency) = entries.get(RUNTIME) else {
                continue;
            };
            let forwards = dependency
                .get("features")
                .and_then(Value::as_array)
                .is_some_and(|features| {
                    features
                        .iter()
                        .any(|feature| feature.as_str() == Some(HOST))
                });
            if forwards && !HOST_OWNERS.contains(&owner) {
                found.push(format!(
                    "{path}: [{prefix}{section}] {RUNTIME} enables `{HOST}`, which only a host adapter may use; allowed owners are {}",
                    HOST_OWNERS.join(", ")
                ));
            }
        }
    }
    found
}

fn tables(manifest: &Table) -> Vec<(String, &Table)> {
    let targets = manifest
        .get("target")
        .and_then(Value::as_table)
        .into_iter()
        .flat_map(|targets| {
            targets
                .iter()
                .filter_map(|(cfg, value)| Some((format!("target.{cfg}."), value.as_table()?)))
        });
    std::iter::once((String::new(), manifest))
        .chain(targets)
        .collect()
}

/// facade 的 feature 只选依赖，不把 `procedure-host` 漏给应用。
fn facade_forwards(manifest: &Table) -> Vec<String> {
    manifest
        .get("features")
        .and_then(Value::as_table)
        .into_iter()
        .flatten()
        .filter(|(_, forwards)| {
            forwards.as_array().is_some_and(|entries| {
                entries
                    .iter()
                    .any(|entry| entry.as_str() == Some("kxed-runtime/procedure-host"))
            })
        })
        .map(|(feature, _)| {
            format!("{FACADE}: feature `{feature}` forwards `kxed-runtime/procedure-host`; the facade must not hand a non-adapter crate the host feature")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::violations;

    fn checked(path: &str, text: &str) -> Vec<String> {
        violations(&[(path.to_owned(), text.to_owned())]).unwrap()
    }

    #[test]
    fn only_a_host_adapter_may_enable_the_feature() {
        let adapter = r#"
[package]
name = "kxed-plugins"
[dependencies]
kxed-runtime = { workspace = true, features = ["procedure-host"] }
"#;
        assert!(checked("crates/plugins/Cargo.toml", adapter).is_empty());

        let application = r#"
[package]
name = "kxed-example-app"
[dependencies]
kxed-runtime = { workspace = true, features = ["procedure-host"] }
"#;
        let found = checked("examples/app/Cargo.toml", application);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("examples/app/Cargo.toml"), "{found:?}");
    }

    #[test]
    fn the_facade_never_forwards_it() {
        let facade = r#"
[package]
name = "kxed"
[features]
leak = ["kxed-runtime/procedure-host"]
clean = ["kxed-core/multipart"]
"#;
        let found = checked("crates/kxed/Cargo.toml", facade);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("`leak`"), "{found:?}");
    }
}
