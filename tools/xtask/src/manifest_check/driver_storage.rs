//! facade 的 `seaorm-<db>` 必须同时打开 auth 与 session 的同名驱动存储：只开 `livecell-fly-seaorm` 加 `seaorm-*` 的应用
//! 没有 `auth-<db>`，缺了这两项时 `SqlAuthStore` 的探测连接复查不编入，池占满时 readiness 误转红。

use anyhow::{Context, Result};
use toml::{Table, Value};

const DRIVERS: [(&str, &str); 3] = [
    ("seaorm-sqlite", "storage-sqlite"),
    ("seaorm-postgres", "storage-postgres"),
    ("seaorm-mysql", "storage-mysql"),
];
const PLUGINS: [&str; 2] = ["kxed-plugin-auth", "kxed-plugin-session"];

pub(crate) fn violations(facade: &str) -> Result<Vec<String>> {
    let manifest: Table = facade
        .parse()
        .context("crates/kxed/Cargo.toml is not valid TOML")?;
    let features = manifest
        .get("features")
        .and_then(Value::as_table)
        .context("crates/kxed/Cargo.toml has no [features]")?;
    let mut found = Vec::new();
    for (feature, storage) in DRIVERS {
        let enabled: Vec<&str> = features
            .get(feature)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        for plugin in PLUGINS {
            let wanted = format!("{plugin}?/{storage}");
            if !enabled.contains(&wanted.as_str()) {
                found.push(format!(
                    "crates/kxed/Cargo.toml: feature {feature} must enable \"{wanted}\"; FlyAccountPlugin::database built with only livecell-fly-seaorm and {feature} otherwise lacks the authentication store's probe-connection recheck"
                ));
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::violations;

    #[test]
    fn every_driver_feature_enables_both_storages() {
        let complete = "[features]\nseaorm-sqlite = [\"kxed-plugin-auth?/storage-sqlite\", \"kxed-plugin-session?/storage-sqlite\"]\nseaorm-postgres = [\"kxed-plugin-auth?/storage-postgres\", \"kxed-plugin-session?/storage-postgres\"]\nseaorm-mysql = [\"kxed-plugin-auth?/storage-mysql\", \"kxed-plugin-session?/storage-mysql\"]\n";
        assert!(violations(complete).unwrap().is_empty());
    }

    #[test]
    fn a_missing_storage_names_the_feature_and_the_consequence() {
        let partial = "[features]\nseaorm-sqlite = [\"kxed-plugin-auth?/storage-sqlite\"]\nseaorm-postgres = [\"kxed-plugin-auth?/storage-postgres\", \"kxed-plugin-session?/storage-postgres\"]\nseaorm-mysql = [\"kxed-plugin-auth?/storage-mysql\", \"kxed-plugin-session?/storage-mysql\"]\n";
        let found = violations(partial).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("seaorm-sqlite must enable \"kxed-plugin-session?/storage-sqlite\"")
        );
        assert!(found[0].contains("probe-connection recheck"));
    }

    #[test]
    fn the_repository_facade_passes() {
        let facade = std::fs::read_to_string(
            crate::support::workspace_root().join("crates/kxed/Cargo.toml"),
        )
        .unwrap();
        assert_eq!(violations(&facade).unwrap(), Vec::<String>::new());
    }
}
