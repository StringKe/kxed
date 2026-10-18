//! facade 的 `seaorm-<db>` 必须同时打开 auth、session 与 Fly 的同名驱动存储：只开 `livecell-fly-seaorm` 加 `seaorm-*` 的应用
//! 没有 `auth-<db>`，缺了 auth 与 session 时 `SqlAuthStore` 的探测连接复查不编入，池占满时 readiness 误转红；
//! 缺了 Fly 时它的 SeaORM 服务读不到驱动错误，回滚与连接池拒绝都按「可能已生效」提示。

use anyhow::{Context, Result};
use toml::{Table, Value};

const DRIVERS: [(&str, &str); 3] = [
    ("seaorm-sqlite", "storage-sqlite"),
    ("seaorm-postgres", "storage-postgres"),
    ("seaorm-mysql", "storage-mysql"),
];
const PROBE: &str = "FlyAccountPlugin::database built with only livecell-fly-seaorm and that feature otherwise lacks the authentication store's probe-connection recheck";
const DRIVER_ERRORS: &str = "Fly's SeaORM services otherwise cannot read driver errors and report rolled-back transactions and refused pool connections as unconfirmed writes";
const PLUGINS: [(&str, &str); 3] = [
    ("kxed-plugin-auth", PROBE),
    ("kxed-plugin-session", PROBE),
    ("kxed-livecell-fly", DRIVER_ERRORS),
];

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
        for (plugin, consequence) in PLUGINS {
            let wanted = format!("{plugin}?/{storage}");
            if !enabled.contains(&wanted.as_str()) {
                found.push(format!(
                    "crates/kxed/Cargo.toml: feature {feature} must enable \"{wanted}\"; {consequence}"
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
    fn every_driver_feature_enables_every_storage() {
        let complete = "[features]\nseaorm-sqlite = [\"kxed-plugin-auth?/storage-sqlite\", \"kxed-plugin-session?/storage-sqlite\", \"kxed-livecell-fly?/storage-sqlite\"]\nseaorm-postgres = [\"kxed-plugin-auth?/storage-postgres\", \"kxed-plugin-session?/storage-postgres\", \"kxed-livecell-fly?/storage-postgres\"]\nseaorm-mysql = [\"kxed-plugin-auth?/storage-mysql\", \"kxed-plugin-session?/storage-mysql\", \"kxed-livecell-fly?/storage-mysql\"]\n";
        assert!(violations(complete).unwrap().is_empty());
    }

    #[test]
    fn a_missing_storage_names_the_feature_and_the_consequence() {
        let partial = "[features]\nseaorm-sqlite = [\"kxed-plugin-auth?/storage-sqlite\", \"kxed-livecell-fly?/storage-sqlite\"]\nseaorm-postgres = [\"kxed-plugin-auth?/storage-postgres\", \"kxed-plugin-session?/storage-postgres\", \"kxed-livecell-fly?/storage-postgres\"]\nseaorm-mysql = [\"kxed-plugin-auth?/storage-mysql\", \"kxed-plugin-session?/storage-mysql\"]\n";
        let found = violations(partial).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found[0].contains("seaorm-sqlite must enable \"kxed-plugin-session?/storage-sqlite\"")
        );
        assert!(found[0].contains("probe-connection recheck"));
        assert!(found[1].contains("seaorm-mysql must enable \"kxed-livecell-fly?/storage-mysql\""));
        assert!(found[1].contains("rolled-back transactions"));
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
