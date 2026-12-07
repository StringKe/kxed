//! facade 的 `seaorm-<db>` 必须打开 `kxed-plugins/seaorm-<db>` 与 `kxed-livecell?/fly-<db>`，
//! 且不得隐式开启 `task-<db>` 或 `task-sql`（避免仅做 SeaORM 内存测试的应用落盘默认任务库）。

use anyhow::{Context, Result};
use toml::{Table, Value};

const DRIVERS: [&str; 3] = ["sqlite", "postgres", "mysql"];
const PLUGINS_MSG: &str = "kxed-plugins SeaORM/auth/session stores otherwise lack the matching SQL driver and probe-connection recheck";
const FLY_MSG: &str = "Fly's SeaORM services otherwise cannot read driver errors and report rolled-back transactions and refused pool connections as unconfirmed writes";
const TASK_FORBIDDEN_MSG: &str = "task SQL storage must be opted in explicitly via task-<db> so seaorm-<db> (e.g. in dev-dependencies) never activates default task storage implicitly";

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
            (format!("kxed-livecell?/fly-{db}"), FLY_MSG),
        ];
        for (wanted, consequence) in required {
            if !enabled.contains(&wanted.as_str()) {
                found.push(format!(
                    "crates/kxed/Cargo.toml: feature {feature} must enable \"{wanted}\"; {consequence}"
                ));
            }
        }
        for forbidden in [format!("task-{db}"), "task-sql".to_owned()] {
            if enabled.contains(&forbidden.as_str()) {
                found.push(format!(
                    "crates/kxed/Cargo.toml: feature {feature} must not implicitly enable \"{forbidden}\"; {TASK_FORBIDDEN_MSG}"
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
    fn every_driver_feature_enables_plugins_and_fly_without_task_coupling() {
        let complete = "[features]\nseaorm-sqlite = [\"kxed-plugins/seaorm-sqlite\", \"kxed-livecell?/fly-sqlite\"]\nseaorm-postgres = [\"kxed-plugins/seaorm-postgres\", \"kxed-livecell?/fly-postgres\"]\nseaorm-mysql = [\"kxed-plugins/seaorm-mysql\", \"kxed-livecell?/fly-mysql\"]\n";
        assert!(violations(complete).unwrap().is_empty());
    }

    #[test]
    fn missing_driver_or_implicit_task_coupling_is_reported() {
        let broken = "[features]\nseaorm-sqlite = [\"kxed-plugins/seaorm-sqlite\", \"task-sqlite\", \"kxed-livecell?/fly-sqlite\"]\nseaorm-postgres = [\"kxed-plugins/seaorm-postgres\", \"kxed-livecell?/fly-postgres\"]\nseaorm-mysql = [\"kxed-plugins/seaorm-mysql\"]\n";
        let found = violations(broken).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("seaorm-sqlite must not implicitly enable \"task-sqlite\""));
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
