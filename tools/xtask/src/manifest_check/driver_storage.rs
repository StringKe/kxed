//! facade 的 `seaorm-<db>` 必须同时打开 `kxed-plugins/seaorm-<db>`、`task-<db>` 与 `kxed-livecell?/fly-<db>`：
//! 缺了 plugins 驱动时认证与会话存储探测连接复查不编入；缺了 Fly 驱动时 SeaORM 服务读不到驱动错误。

use anyhow::{Context, Result};
use toml::{Table, Value};

const DRIVERS: [&str; 3] = ["sqlite", "postgres", "mysql"];
const PLUGINS_MSG: &str = "kxed-plugins SeaORM/auth/session stores otherwise lack the matching SQL driver and probe-connection recheck";
const TASK_MSG: &str = "kxed-runtime task SQL storage otherwise lacks the matching SQL driver";
const FLY_MSG: &str = "Fly's SeaORM services otherwise cannot read driver errors and report rolled-back transactions and refused pool connections as unconfirmed writes";

pub(crate) fn violations(facade: &str) -> Result<Vec<String>> {
    let manifest: Table = facade
        .parse()
        .context("crates/kxed/Cargo.toml is not valid TOML")?;
    let features = manifest
        .get("features")
        .and_then(Value::as_table)
        .context("crates/kxed/Cargo.toml has no [features]")?;
    let mut found = Vec::new();
    for db in DRIVERS {
        let feature = format!("seaorm-{db}");
        let enabled: Vec<&str> = features
            .get(&feature)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let required = [
            (format!("kxed-plugins/seaorm-{db}"), PLUGINS_MSG),
            (format!("task-{db}"), TASK_MSG),
            (format!("kxed-livecell?/fly-{db}"), FLY_MSG),
        ];
        for (wanted, consequence) in required {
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
        let complete = "[features]\nseaorm-sqlite = [\"kxed-plugins/seaorm-sqlite\", \"task-sqlite\", \"kxed-livecell?/fly-sqlite\"]\nseaorm-postgres = [\"kxed-plugins/seaorm-postgres\", \"task-postgres\", \"kxed-livecell?/fly-postgres\"]\nseaorm-mysql = [\"kxed-plugins/seaorm-mysql\", \"task-mysql\", \"kxed-livecell?/fly-mysql\"]\n";
        assert!(violations(complete).unwrap().is_empty());
    }

    #[test]
    fn a_missing_storage_names_the_feature_and_the_consequence() {
        let partial = "[features]\nseaorm-sqlite = [\"kxed-plugins/seaorm-sqlite\", \"kxed-livecell?/fly-sqlite\"]\nseaorm-postgres = [\"kxed-plugins/seaorm-postgres\", \"task-postgres\", \"kxed-livecell?/fly-postgres\"]\nseaorm-mysql = [\"kxed-plugins/seaorm-mysql\", \"task-mysql\"]\n";
        let found = violations(partial).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("seaorm-sqlite must enable \"task-sqlite\""));
        assert!(found[1].contains("seaorm-mysql must enable \"kxed-livecell?/fly-mysql\""));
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
