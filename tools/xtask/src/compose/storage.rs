use super::{contract, text, SECRET_DIR};
use anyhow::Result;
use serde_json::{Map, Value};

pub(super) fn application(
    topology: &str,
    name: &str,
    service: &Value,
    env: &Map<String, Value>,
) -> Result<()> {
    if matches!(topology, "split" | "full-stack") {
        contract(
            !env.contains_key("KXED__TASKS__STORAGE__URL")
                && service.get("secrets").and_then(Value::as_array).is_some_and(|secrets| {
                    secrets.iter().any(|secret| text(secret, "source") == Some("tasks_config") && text(secret, "target") == Some(format!("{SECRET_DIR}/tasks.toml").as_str()))
                }),
            format!("{topology}/{name} must mount the shared Task storage config without an environment override"),
        )?;
        contract(
            service
                .pointer("/depends_on/postgres/condition")
                .and_then(Value::as_str)
                == Some("service_healthy"),
            format!("{topology}/{name} must wait for the Task database"),
        )
    } else {
        contract(
            env.get("KXED__TASKS__STORAGE__URL").and_then(Value::as_str) == Some("sqlite:///var/lib/kxed/tasks.sqlite?mode=rwc") && persistent_volume(service, "/var/lib/kxed"),
            format!("{topology}/{name} must persist the configured SQLite Task database in a writable named volume"),
        )
    }
}

pub(super) fn database(topology: &str, service: &Value) -> Result<()> {
    contract(
        persistent_volume(service, "/var/lib/postgresql/data"),
        format!("{topology}/postgres must persist Task state in a writable named volume"),
    )
}

fn persistent_volume(service: &Value, target: &str) -> bool {
    service
        .get("volumes")
        .and_then(Value::as_array)
        .is_some_and(|volumes| {
            volumes.iter().any(|volume| {
                text(volume, "type") == Some("volume")
                    && text(volume, "target") == Some(target)
                    && text(volume, "source").is_some_and(|source| !source.is_empty())
                    && volume.get("read_only").and_then(Value::as_bool) != Some(true)
            })
        })
}
